//! digest-v2 (DECISIONS DG-1..DG-9): the sections of the daily digest that `finish` builds ([`crate::daily`]'s `build_digest`).
//!
//! The digest leads with what the user should act on, then what changed for them, then one line of what is still open; the run's
//! header carries the counts and the review line comes last. Everything is read from the store through two Level-1 reads, so the
//! digest uses the same closure the default `my_asks` view uses:
//!
//! * `commitments.asks` with `include_done` and `include_waiting`, every page ([`gather`]): the user's rows with their `band` and
//!   `closure`, the waiting rows, the closures the run's documents made;
//! * `commitments.query` of kind decision and blocker on the run's documents, 20 documents a read.
//!
//! What an earlier digest listed is read from the earlier runs' `state.json` ([`load_priors`], DG-3): a v2 digest keeps its entries in
//! `listed`; a digest from before digest-v2 is matched by its ask lines.
//!
//! The two rules a row is read with live in `tks-asks` (DG-C, debt5-fix D6F-2), next to the view they describe:
//! [`tks_asks::my_asks::listed_by_default`] (the default `my_asks` view lists the band: the "Still open" counts, which cite
//! `tks_my_asks`) and
//! [`tks_asks::my_asks::needs_action`] (stricter: "Act on" leaves out a listed row the reader answered or that was followed up, DG-2).

use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use tks_core::SortDyn;
use tks_pull::pyjson::{py_str, str_or_empty, truthy};

/// At most this many rows under "Act on".
pub(crate) const ACT_MAX: usize = 5;
/// At most this many lines under "What changed" (the withdrawn count is one of them).
pub(crate) const CHANGED_MAX: usize = 5;
/// The earlier runs [`load_priors`] reads: those started at most this many days before the run.
const PRIOR_DAYS: i64 = 14;

fn gs<'a>(x: &'a Value, k: &str) -> &'a str {
    x.get(k).and_then(Value::as_str).unwrap_or("")
}

fn day10(s: &str) -> &str {
    s.get(..10).unwrap_or(s)
}

fn doc_of(x: &Value) -> &str {
    x.get("source").map_or("", |s| gs(s, "doc_id"))
}

fn closure_state(x: &Value) -> &str {
    x.get("closure").map_or("", |c| gs(c, "state"))
}

fn closure_doc(x: &Value) -> &str {
    x.get("closure").map_or("", |c| gs(c, "doc_id"))
}

/// D37 (digest-review): the document that closed a settled row. A closure record names it; a row with no closure record whose band
/// is `done` was closed by its own record (a newer revision of its document stated it done, e.g. a ticket resolved by its
/// correspondence), so the closing document is the row's own.
fn closing_doc(x: &Value) -> &str {
    let c = closure_doc(x);
    if c.is_empty() && x.get("closure").is_none_or(Value::is_null) && gs(x, "band") == "done" {
        doc_of(x)
    } else {
        c
    }
}

/// Is the row the user's (not a waiting row)? [`tks_asks::my_asks::MINE`].
pub(crate) fn is_mine(x: &Value) -> bool {
    tks_asks::my_asks::MINE.contains(&gs(x, "role"))
}

/// The key a digest lists a row under: its document and the first 60 characters of its text, so a revision that re-extracts the row
/// under a new `rec_id` is still the row an earlier digest listed (DG-3).
pub(crate) fn key_of(x: &Value) -> String {
    let t = tks_pull::pystr::collapse(gs(x, "text"), " ");
    format!(
        "{}|{}",
        doc_of(x),
        tks_pull::pystr::head(tks_pull::pystr::strip(&t), 60)
    )
}

fn short(sv: &str, n: usize) -> String {
    let t = tks_pull::pystr::strip(&tks_pull::pystr::collapse(sv, " ")).to_string();
    if tks_pull::pystr::clen(&t) <= n {
        t
    } else {
        tks_pull::pystr::rstrip(&tks_pull::pystr::head(&t, n - 1)).to_string() + "\u{2026}"
    }
}

/// `Last, First` -> `First Last`; anything else as it is.
fn person_name(s: &str) -> String {
    match s.split_once(", ") {
        Some((last, first)) if !last.contains(',') && !first.contains(',') && !first.trim().is_empty() => {
            format!("{} {}", first.trim(), last.trim())
        }
        _ => s.trim().to_string(),
    }
}

/// The local day of a run id (`20261222T013817Z` -> `2026-12-21` in Pacific time), `None` when the id is no stamp.
#[must_use]
pub fn run_day(run_id: &str) -> Option<String> {
    run_secs(run_id).map(tks_pull::tz::local_day)
}

/// The UTC seconds of a run id stamp.
pub(crate) fn run_secs(run_id: &str) -> Option<i64> {
    let n = |a: usize, b: usize| run_id.get(a..b).and_then(|x| x.parse::<i64>().ok());
    if run_id.len() < 16 || run_id.as_bytes().get(8) != Some(&b'T') {
        return None;
    }
    // D44: a stamp with an out-of-range month, day or time is no stamp
    tks_pull::tz::civil_secs(n(0, 4)?, n(4, 6)?, n(6, 8)?, n(9, 11)?, n(11, 13)?, n(13, 15)?)
}

/// One earlier posted digest (DG-3).
#[derive(Debug, Clone, Default)]
pub(crate) struct Prior {
    /// its run's local day
    pub day: String,
    /// its "Act on" entries `{key, rec_id, asked, since}` (a v2 digest)
    pub act: Vec<Value>,
    /// the keys of its "What changed" items (a v2 digest)
    pub changed: BTreeSet<String>,
    /// its lines (a digest from before digest-v2 is matched by them)
    pub lines: Vec<String>,
}

impl Prior {
    /// The prior of one run state, when its digest was posted.
    pub(crate) fn of_state(st: &Value) -> Option<Self> {
        let d = st.get("finish")?.get("digest")?;
        if d.get("post") != Some(&json!(true)) {
            return None;
        }
        let day = run_day(&str_or_empty(st.get("run_id")))?;
        let listed = d.get("listed");
        let arr = |k: &str| {
            listed
                .and_then(|l| l.get(k))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        Some(Self {
            day,
            act: arr("act"),
            changed: arr("changed")
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            lines: if listed.is_some() {
                Vec::new()
            } else {
                d.get("lines")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(py_str)
                    .collect()
            },
        })
    }

    /// When this digest listed the row: `(since, carry)`; `carry` is true for an ask from a person a v2 digest listed (DG-b repeats
    /// only those: a line of a digest from before digest-v2 keeps the row from being new again, and never repeats it).
    fn listed(&self, x: &Value) -> Option<(String, bool)> {
        let key = key_of(x);
        let rid = gs(x, "rec_id");
        if let Some(e) = self
            .act
            .iter()
            .find(|e| gs(e, "key") == key || (!rid.is_empty() && gs(e, "rec_id") == rid))
        {
            let since = Some(gs(e, "since"))
                .filter(|s| !s.is_empty())
                .unwrap_or(&self.day);
            return Some((since.to_string(), e.get("asked") == Some(&json!(true))));
        }
        // a digest from before digest-v2: `- <due>: <text, 90> (<doc>[, from <who>])`
        let doc = doc_of(x);
        let text = short(gs(x, "text"), 90);
        self.lines
            .iter()
            .any(|l| {
                l.starts_with("- ") && !doc.is_empty() && l.contains(&format!("({doc}")) && l.contains(&text)
            })
            .then(|| (self.day.clone(), false))
    }
}

/// D42 (digest-review): the order of run ids: by stamp, then by the sequence a run started in the same second as an earlier one
/// carries (`<stamp>`, `<stamp>-2`, `<stamp>-3`, ..., `-10` after `-9`).
pub(crate) fn run_order(run_id: &str) -> (String, u32) {
    match run_id.rsplit_once('-') {
        Some((stamp, n))
            if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && run_secs(stamp).is_some() =>
        {
            (stamp.to_string(), n.parse().unwrap_or(u32::MAX))
        }
        _ => (run_id.to_string(), 1),
    }
}

/// The posted digests of the runs before `run_id` under `run_root` ([`run_order`]: an earlier run of the same second counts), oldest
/// first, started at most [`PRIOR_DAYS`] days before it.
pub(crate) fn load_priors(run_root: &Path, run_id: &str) -> Vec<Prior> {
    let Some(start) = run_secs(run_id) else {
        return Vec::new();
    };
    let me = run_order(run_id);
    let mut names: Vec<String> = std::fs::read_dir(run_root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| {
            run_order(n) < me && run_secs(n).is_some_and(|s| s >= start - PRIOR_DAYS * 86_400 && s <= start)
        })
        .collect();
    names.sort_by_key_dyn(|n| run_order(n));
    names
        .iter()
        .filter_map(|n| {
            let t = std::fs::read_to_string(run_root.join(n).join("state.json")).ok()?;
            Prior::of_state(&tks_core::json::parse_str(&t).ok()?)
        })
        .collect()
}

/// What the digest reads from the store.
#[derive(Debug, Clone, Default)]
pub(crate) struct Inputs {
    /// every row of `commitments.asks` with `include_done` and `include_waiting`
    pub asks: Vec<Value>,
    /// decisions and blockers of the run's documents (`commitments.query`)
    pub records: Vec<Value>,
    /// the reader (`person` of the asks answer)
    pub person: String,
    /// the run's documents
    pub docs: BTreeSet<String>,
    /// the run's documents that came in as a newer revision (D37: a row its own revision closed is a change)
    pub revised: BTreeSet<String>,
    /// the earlier posted digests, oldest first
    pub priors: Vec<Prior>,
    /// the digest's day (the user's local day)
    pub today: String,
    /// a rebuild of an earlier day (the measurement): rows from documents dated after it are left out of "Act on" and "What changed"
    /// (the "Still open" counts read every row, as the view they cite)
    pub upto: Option<String>,
    /// SG-1: the newest document date of each doc-id prefix (`ms`, `em`, ...) in the store, up to `upto` ([`newest_by_prefix`])
    pub newest: BTreeMap<String, String>,
    /// D47: an open ask that escalates within this many days leads "Act on" (`poc.asks.escalation_lead_days`)
    pub escalation_lead: i64,
}

/// SG-1: a pulled source of the run (`pulled` in `pull_sources.json`; a drop folder is not): its name, its doc-id prefix
/// (`make_doc::KINDS`) and what one document of it is.
pub(crate) type Pulled = (String, String, String);

/// The pulled sources a run recorded at `begin` (`source_meta`).
pub(crate) fn pulled_of(state: &Value) -> Vec<Pulled> {
    state
        .get("source_meta")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|m| m.get("pulled").and_then(Value::as_bool) == Some(true))
        .map(|m| {
            (
                gs(m, "name").to_string(),
                gs(m, "prefix").to_string(),
                gs(m, "label").to_string(),
            )
        })
        .collect()
}

/// SG-1: a pulled source silent this long (weekdays after its newest document, up to today) is named in the digest.
pub(crate) const SILENT_WEEKDAYS: i64 = 3;

/// SG-1: the newest document date per doc-id prefix (the part before the first `-`), from `documents.list` (newest first), every
/// page; `as_of` (a rebuild of an earlier day) leaves out documents dated after it.
pub(crate) fn newest_by_prefix(
    call: &mut dyn FnMut(&str, &Value) -> Option<Value>,
    as_of: Option<&str>,
) -> BTreeMap<String, String> {
    let mut a = json!({"limit": 200});
    if let Some(d) = as_of {
        a["date_to"] = json!(d);
    }
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    for d in crate::daily::all_pages(|x| call("documents.list", x), &a, "items") {
        let (id, date) = (gs(&d, "doc_id"), day10(gs(&d, "date")));
        if let Some((p, _)) = id.split_once('-')
            && !date.is_empty()
        {
            let e = out.entry(p.to_string()).or_default();
            if date > e.as_str() {
                *e = date.to_string();
            }
        }
    }
    out
}

/// Days since 1970-01-01 of a `YYYY-MM-DD` day.
fn epoch_day(d: &str) -> Option<i64> {
    let n = |a: usize, b: usize| d.get(a..b)?.parse::<i64>().ok();
    let (y, m, dd) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + dd - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// The weekdays (Monday to Friday) after `since` up to and including `today`; 0 when `today` is not after it.
pub(crate) fn weekdays_after(since: &str, today: &str) -> i64 {
    let (Some(a), Some(b)) = (epoch_day(since), epoch_day(today)) else {
        return 0;
    };
    // 1970-01-01 was a Thursday: (day + 3) mod 7 is 0 on a Monday
    i64::try_from(((a + 1)..=b).filter(|d| (d + 3).rem_euclid(7) < 5).count()).unwrap_or(i64::MAX)
}

/// SG-1: the pulled sources this run listed with no candidate although their newest document (by prefix; the window's day when the
/// store has none) is [`SILENT_WEEKDAYS`] or more weekdays before today and another pulled source has a newer document. `listed`:
/// `(source, candidates, window)` of the sources this run marked `ok`. Each part reads `meetings: no summary mail since 12-18`.
pub(crate) fn silent_sources(
    today: &str,
    listed: &[(String, usize, Option<String>)],
    newest: &BTreeMap<String, String>,
    pulled: &[Pulled],
) -> Vec<String> {
    let mut out = Vec::new();
    for (src, prefix, noun) in pulled {
        let Some((_, _, win)) = listed.iter().find(|(s, n, _)| s == src && *n == 0) else {
            continue;
        };
        let Some(since) = newest
            .get(prefix)
            .cloned()
            .or_else(|| win.as_deref().map(|w| day10(w).to_string()))
            .filter(|d| d.len() == 10)
        else {
            continue;
        };
        let others_newer = pulled
            .iter()
            .any(|(_, p, _)| p != prefix && newest.get(p).is_some_and(|d| *d > since));
        if others_newer && weekdays_after(&since, today) >= SILENT_WEEKDAYS {
            out.push(format!("{src}: no {noun} since {}", &since[5..]));
        }
    }
    out
}

/// The two reads of [`Inputs`], every page of each (AR-4). `as_of` is for a rebuild of an earlier day; a run passes `None`.
pub(crate) fn gather(
    call: &mut dyn FnMut(&str, &Value) -> Option<Value>,
    docs: &[String],
    as_of: Option<&str>,
) -> (Vec<Value>, Vec<Value>, String) {
    let mut a = json!({"include_done": true, "include_waiting": true, "limit": 200});
    if let Some(d) = as_of {
        a["as_of"] = json!(d);
    }
    let mut person = String::new();
    let asks = crate::daily::all_pages(
        |x| {
            let r = call("commitments.asks", x)?;
            if person.is_empty() {
                person = gs(&r, "person").to_string();
            }
            Some(r)
        },
        &a,
        "asks",
    );
    let mut records = Vec::new();
    for chunk in docs.chunks(20) {
        let q = json!({"kind": ["decision", "blocker"], "doc": chunk, "limit": 200});
        records.extend(crate::daily::all_pages(
            |x| call("commitments.query", x),
            &q,
            "commitments",
        ));
    }
    (asks, records, person)
}

/// The digest's sections (DG-1).
#[derive(Debug, Clone, Default)]
pub(crate) struct Sections {
    pub act_lines: Vec<String>,
    pub act_total: usize,
    pub act_entries: Vec<Value>,
    pub changed_lines: Vec<String>,
    pub changed_total: usize,
    pub changed_keys: Vec<String>,
    pub still_open: String,
    /// the run's own new open rows of the user's (the `asks` count of the digest)
    pub new_asks: usize,
    /// DG-a: every "Act on" row was listed by a digest posted earlier the same day and nothing changed
    pub same_as_today: bool,
}

struct Cand {
    /// D47: 0 escalated, 1 escalates within the lead (or its day passed), 2 neither
    urgent: u8,
    rank: u8,
    carried: bool,
    since: String,
    row: Value,
}

/// Build the sections from [`Inputs`] and the run's slips.
#[allow(clippy::too_many_lines)]
pub(crate) fn sections(inp: &Inputs, slips: &[Value], act_room: usize, changed_room: usize) -> Sections {
    let today = inp.today.as_str();
    let upto_ok = |x: &Value| {
        inp.upto
            .as_deref()
            .is_none_or(|u| day10(x.get("source").map_or("", |s| gs(s, "date"))) <= u)
    };
    // a closure counts when it is dated on or before the rebuilt day; a run counts every closure the store holds
    let until = inp.upto.as_deref();
    let rows: Vec<&Value> = inp.asks.iter().filter(|x| upto_ok(x)).collect();
    // DG-C: "Act on" reads the stricter rule (a listed row the reader answered or that was followed up needs no action now)
    let mine_open: Vec<&Value> = rows
        .iter()
        .copied()
        .filter(|x| tks_asks::my_asks::needs_action(x, until))
        .collect();
    let my_docs: BTreeSet<&str> = mine_open.iter().map(|x| doc_of(x)).collect();
    let on_mine = |r: &Value| {
        let d = gs(r, "source_doc");
        inp.docs.contains(d)
            && ((!inp.person.is_empty() && gs(r, "owner_entity_id") == inp.person) || my_docs.contains(d))
    };
    let mut blockers: BTreeMap<String, String> = BTreeMap::new();
    let mut decisions: Vec<&Value> = Vec::new();
    let mut blocker_rows: Vec<&Value> = Vec::new();
    for r in inp.records.iter().filter(|r| on_mine(r)) {
        match (gs(r, "kind"), gs(r, "status")) {
            ("blocker", "blocked" | "open") => {
                blockers
                    .entry(gs(r, "source_doc").to_string())
                    .or_insert_with(|| gs(r, "text").to_string());
                blocker_rows.push(r);
            }
            ("decision", "done" | "planned") => decisions.push(r),
            _ => {}
        }
    }
    let last_day = inp
        .priors
        .iter()
        .map(|p| p.day.as_str())
        .filter(|d| *d < today)
        .max();
    let due_now = |x: &Value| {
        let due = day10(gs(x, "due"));
        if due.is_empty() {
            return false;
        }
        let end = Some(day10(gs(x, "due_end")))
            .filter(|e| !e.is_empty())
            .unwrap_or(due);
        (due <= today && today <= end) || last_day.is_some_and(|l| l < due && due <= today)
    };
    let listed = |x: &Value| -> Option<(String, bool)> {
        let mut first: Option<(String, bool)> = None;
        for p in &inp.priors {
            if let Some((s, a)) = p.listed(x) {
                first = Some(match first {
                    Some((s0, a0)) => (s0.min(s), a0 || a),
                    None => (s, a),
                });
            }
        }
        first
    };
    let asked = |x: &Value| {
        let w = gs(x, "asked_by").trim();
        !w.is_empty() && w != inp.person
    };
    // D47: an open ask that a later message reports escalated, or whose escalation day is within the lead, leads "Act on"
    let urgent = |x: &Value| -> u8 {
        let Some(e) = x.get("escalates").filter(|e| e.is_object()) else {
            return 2;
        };
        if x.get("escalated").is_some_and(Value::is_object) {
            return 0;
        }
        match (epoch_day(gs(e, "at")), epoch_day(today)) {
            (Some(a), Some(t)) if a - t <= inp.escalation_lead => 1,
            _ => 2,
        }
    };
    // Act on: the run's new open rows, rows due today, asks from a person listed on an earlier day (DG-b)
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut cands: Vec<Cand> = Vec::new();
    let mut new_asks = 0usize;
    // DG-5: a milestone is a checkpoint, not something to do (my_asks makes a passed one stale, SJ-6); it stays in the counts
    for x in mine_open.iter().filter(|x| gs(x, "kind") != "milestone") {
        let before = listed(x);
        let fresh = inp.docs.contains(doc_of(x)) && before.is_none();
        new_asks += usize::from(inp.docs.contains(doc_of(x)) && before.is_none());
        let carried_ask = before
            .as_ref()
            .is_some_and(|(s, carry)| *carry && s.as_str() < today)
            && asked(x);
        if !(fresh || due_now(x) || carried_ask || urgent(x) < 2) || !seen.insert(key_of(x)) {
            continue;
        }
        let rank = if due_now(x) {
            0
        } else if asked(x) {
            1
        } else if blockers.contains_key(doc_of(x)) {
            2
        } else if !gs(x, "due").is_empty() {
            3
        } else {
            4
        };
        let since = before.map_or_else(|| today.to_string(), |(s, _)| s);
        cands.push(Cand {
            urgent: urgent(x),
            rank,
            carried: since.as_str() < today,
            since,
            row: (*x).clone(),
        });
    }
    cands.sort_by_dyn(|a, b| {
        (
            a.urgent,
            a.rank,
            a.carried,
            day10(gs(&a.row, "due")).is_empty(),
            day10(gs(&a.row, "due")),
            doc_of(&a.row),
            gs(&a.row, "text"),
        )
            .cmp(&(
                b.urgent,
                b.rank,
                b.carried,
                day10(gs(&b.row, "due")).is_empty(),
                day10(gs(&b.row, "due")),
                doc_of(&b.row),
                gs(&b.row, "text"),
            ))
    });
    let same_day: Vec<&Prior> = inp.priors.iter().filter(|p| p.day == today).collect();
    let in_today = |x: &Value| same_day.iter().any(|p| p.listed(x).is_some());
    let all_seen_today = !same_day.is_empty() && cands.iter().all(|c| in_today(&c.row));
    let act_n = cands.len().min(act_room);
    let mut act_lines = Vec::new();
    let mut act_entries = Vec::new();
    for (i, c) in cands.iter().take(act_n).enumerate() {
        let x = &c.row;
        let due = day10(gs(x, "due"));
        let end = Some(day10(gs(x, "due_end")))
            .filter(|e| !e.is_empty())
            .unwrap_or(due);
        let tag = match c.rank {
            _ if c.urgent < 2 => tks_asks::my_asks::escalation_tag(x).unwrap_or_default(),
            0 if due <= today && today <= end => "due today".to_string(),
            0 | 3 => format!("due {due}"),
            1 => "asked".to_string(),
            2 => "blocked".to_string(),
            _ => "no date".to_string(),
        };
        let blocked = if c.rank == 2 {
            blockers
                .get(doc_of(x))
                .map_or_else(String::new, |b| format!(" (blocked: {})", short(b, 60)))
        } else {
            String::new()
        };
        let since = if c.carried {
            format!(" (since {})", c.since)
        } else {
            String::new()
        };
        let who = if asked(x) {
            format!(", from {}", person_name(gs(x, "asked_by")))
        } else {
            String::new()
        };
        act_lines.push(format!(
            "{}. [{tag}] {}{blocked}{since} ({}{who})",
            i + 1,
            short(gs(x, "text"), 90),
            doc_of(x)
        ));
        let mut entry = json!({"key": key_of(x), "rec_id": gs(x, "rec_id"), "asked": asked(x), "since": c.since, "rank": c.rank});
        if c.urgent < 2 {
            entry["escalates"] = json!(x.get("escalates").map_or("", |e| gs(e, "at")));
        }
        act_entries.push(entry);
    }
    // What changed: closures of the user's rows by the run's documents, slips, decisions and blockers on the user's items, withdrawn
    let shown: BTreeSet<&str> = inp
        .priors
        .iter()
        .flat_map(|p| p.changed.iter().map(String::as_str))
        .collect();
    let mut items: Vec<(String, String)> = Vec::new();
    let mut withdrawn: Vec<String> = Vec::new();
    // D37: a row closed by its own record counts when its document came in as a revision this run or an earlier digest listed
    // the row (a document that arrives already reporting the item done is not a change for the reader)
    let own_close_ok =
        |x: &Value| !closure_doc(x).is_empty() || inp.revised.contains(doc_of(x)) || listed(x).is_some();
    let mut closures: Vec<&Value> = rows
        .iter()
        .copied()
        .filter(|x| {
            is_mine(x)
                && tks_asks::my_asks::settled(x, until)
                && inp.docs.contains(closing_doc(x))
                && own_close_ok(x)
        })
        .collect();
    closures.sort_by_key_dyn(|x| (!asked(x), closure_state(x) != "done", key_of(x)));
    let mut cseen = BTreeSet::new();
    for x in closures {
        let k = format!("c|{}", key_of(x));
        if shown.contains(k.as_str()) || !cseen.insert(k.clone()) {
            continue;
        }
        if closure_state(x) == "withdrawn" {
            withdrawn.push(k);
            continue;
        }
        let state = match closure_state(x) {
            "" => "done",
            "followed_up" => "followed up",
            s => s,
        };
        items.push((
            k,
            format!("- {state}: {} ({})", short(gs(x, "text"), 80), closing_doc(x)),
        ));
    }
    for c in slips {
        let name = c
            .get("subject_name")
            .filter(|v| truthy(v))
            .or_else(|| c.get("subject"))
            .map_or_else(String::new, |v| str_or_empty(Some(v)));
        let k = format!(
            "s|{}|{}|{}",
            gs(c, "doc_id"),
            name,
            py_str(c.get("new").unwrap_or(&Value::Null))
        );
        if shown.contains(k.as_str()) {
            continue;
        }
        let d = c
            .get("delta_days")
            .and_then(Value::as_i64)
            .map_or_else(String::new, |d| format!(" ({d:+} d)"));
        items.push((
            k,
            format!(
                "- slipped: {}: {} -> {}{d} ({})",
                short(&name, 40),
                c.get("old").map_or_else(|| "None".into(), py_str),
                c.get("new").map_or_else(|| "None".into(), py_str),
                gs(c, "doc_id")
            ),
        ));
    }
    for (tag, recs) in [("decided", &decisions), ("blocked", &blocker_rows)] {
        let mut per_doc = BTreeSet::new();
        for r in recs {
            let k = format!(
                "{}|{}|{}",
                &tag[..1],
                gs(r, "source_doc"),
                tks_pull::pystr::head(gs(r, "text"), 40)
            );
            if shown.contains(k.as_str()) || !per_doc.insert(gs(r, "source_doc").to_string()) {
                continue;
            }
            items.push((
                k,
                format!("- {tag}: {} ({})", short(gs(r, "text"), 80), gs(r, "source_doc")),
            ));
        }
    }
    let changed_total = items.len() + withdrawn.len();
    let room = changed_room.saturating_sub(usize::from(!withdrawn.is_empty()));
    let mut changed_lines: Vec<String> = items.iter().take(room).map(|(_, l)| l.clone()).collect();
    if !withdrawn.is_empty() {
        changed_lines.push(format!(
            "- {} item(s) withdrawn by a later message",
            withdrawn.len()
        ));
    }
    // every key is recorded, shown or cut: "since the last digest" is since the last digest's run
    let changed_keys: Vec<String> = items.into_iter().map(|(k, _)| k).chain(withdrawn).collect();
    // DG-C: "Still open" cites tks_my_asks, so it counts what the default view lists in the band (answered / followed-up rows too),
    // over every row of the read: a rebuild of an earlier day (`upto`) counts what `tks_my_asks --as-of` that day lists on the store
    // (`listed_by_default` changes nothing for the two bands counted today, overdue and undated, both listed; it keeps a band the
    // default view does not list from being counted under its name, DGC-2)
    let count = |b: &str| {
        if !tks_asks::my_asks::listed_by_default(b) {
            return 0;
        }
        inp.asks.iter().filter(|x| gs(x, "band") == b).count()
    };
    let waiting = inp.asks.iter().filter(|x| gs(x, "band") == "waiting").count();
    // SG-6: the overdue rows split by ORD-1's `older_overdue` (the split the default `my_asks` page uses, `overdue_older`); the
    // recent ones that fell due since the last posted digest (`-days` <= the days since it) are counted apart
    let (older, recent): (Vec<&Value>, Vec<&Value>) = inp
        .asks
        .iter()
        .filter(|x| tks_asks::my_asks::listed_by_default("overdue") && gs(x, "band") == "overdue")
        .partition(|x| x.as_object().is_some_and(tks_asks::my_asks::older_overdue));
    let gap = inp
        .priors
        .last()
        .and_then(|p| Some(epoch_day(today)? - epoch_day(&p.day)?));
    let since_last = gap.map_or(0, |g| {
        recent
            .iter()
            .filter(|x| x.get("days").and_then(Value::as_i64).is_some_and(|d| -d <= g))
            .count()
    });
    Sections {
        act_total: cands.len(),
        act_lines,
        act_entries,
        changed_lines,
        changed_total,
        same_as_today: all_seen_today && changed_keys.is_empty(),
        changed_keys,
        still_open: format!(
            "Still open: {} overdue in the last {} days{}, {} older; {} undated; {waiting} waiting on others (tks_my_asks).",
            recent.len(),
            tks_asks::my_asks::OLDER_DAYS,
            if since_last > 0 {
                format!(" ({since_last} since the last digest)")
            } else {
                String::new()
            },
            older.len(),
            count("undated")
        ),
        new_asks,
    }
}

/// The section header line: `Act on:` or `Act on (8; top 5):`.
pub(crate) fn section_head(name: &str, total: usize, shown: usize) -> String {
    if total > shown {
        format!("{name} ({total}; top {shown}):")
    } else {
        format!("{name}:")
    }
}

/// `listed` of the digest: what a later digest reads back (DG-3).
pub(crate) fn listed_json(s: &Sections) -> Value {
    json!({"act": s.act_entries, "changed": s.changed_keys})
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One synthetic world: invented people, doc kinds, years 2029-2031; `v` varies the surface (names, wording, doc kind, the order
    /// the rows come in).
    struct World {
        today: String,
        prev: String,
        run_doc: String,
        old_doc: String,
        other_doc: String,
        asker: String,
        rows: Vec<Value>,
        records: Vec<Value>,
    }

    fn world(v: usize) -> World {
        let year = 2029 + (v % 3);
        let kinds = ["em", "tk", "ms", "sl"];
        let k = kinds[v % 4];
        let names = [
            "Quill, Orsolya",
            "Brannigan, Tove",
            "Ostrander, Kemal",
            "Varga, Ines",
            "Lindqvist, Pavo",
            "Achebe, Ruta",
        ];
        let verbs = [
            "review",
            "sign off on",
            "look over",
            "approve",
            "check",
            "comment on",
        ];
        let today = format!("{year}-03-{:02}", 10 + v);
        let prev = format!("{year}-03-{:02}", 9 + v);
        let run_doc = format!("{k}-{year}0310-{v:02}");
        let old_doc = format!("{k}-{year}0201-{v:02}");
        let other_doc = format!("{}-{year}0310-9{v}", kinds[(v + 1) % 4]);
        let asker = names[v].to_string();
        let src = |d: &str, day: &str| json!({"doc_id": d, "date": day});
        let verb = verbs[v];
        let mut rows = vec![
            // a new ask from a person in the run's document
            json!({"rec_id": format!("a{v}"), "text": format!("{asker} asked the reader to {verb} the capacity plan"), "role": "addressee",
                   "asked_by": asker, "band": "undated", "source": src(&run_doc, &today)}),
            // the reader's own item in the run's document, with a blocker on it
            json!({"rec_id": format!("o{v}"), "text": format!("Ship the rollout runbook v{v}"), "role": "own", "band": "undated",
                   "source": src(&run_doc, &today)}),
            // due today, from an old document no run touched
            json!({"rec_id": format!("d{v}"), "text": format!("Send the budget numbers for cell {v}"), "role": "own", "band": "due_soon",
                   "due": today, "source": src(&old_doc, &prev)}),
            // near-miss: closed earlier the same day by the run's document
            json!({"rec_id": format!("x{v}"), "text": format!("Reply to {asker} about the offsite"), "role": "addressee", "asked_by": asker,
                   "band": "done", "source": src(&run_doc, &today), "closure": {"state": "done", "doc_id": run_doc, "date": today}}),
            // near-miss: followed up, still in an open band
            json!({"rec_id": format!("f{v}"), "text": format!("Follow up with the vendor on quote {v}"), "role": "own", "band": "undated",
                   "source": src(&run_doc, &today), "closure": {"state": "followed_up", "doc_id": run_doc, "date": today}}),
            // near-miss: answered
            json!({"rec_id": format!("n{v}"), "text": format!("Answer {asker}'s question about the badge"), "role": "addressee",
                   "asked_by": asker, "band": "answered", "source": src(&run_doc, &today),
                   "closure": {"state": "answered", "doc_id": run_doc, "date": today}}),
            // near-miss: withdrawn by the run's document
            json!({"rec_id": format!("w{v}"), "text": format!("Book the room for week {v}"), "role": "own", "band": "done",
                   "source": src(&old_doc, &prev), "closure": {"state": "withdrawn", "doc_id": run_doc, "date": today}}),
            // near-miss: due tomorrow, from an old document (not due today, not new)
            json!({"rec_id": format!("t{v}"), "text": format!("Prepare slides for review {v}"), "role": "own", "band": "due_soon",
                   "due": format!("{year}-03-{:02}", 11 + v), "source": src(&old_doc, &prev)}),
            // near-miss: a milestone due today (a checkpoint, DG-5)
            json!({"rec_id": format!("m{v}"), "kind": "milestone", "text": format!("Cutover checkpoint {v} (complete)"), "role": "own",
                   "band": "due_soon", "due": today, "source": src(&run_doc, &today)}),
            // near-miss: someone else's row (waiting on them)
            json!({"rec_id": format!("g{v}"), "text": "Send the reader the logs", "role": "waiting", "band": "waiting", "source": src(&run_doc, &today)}),
            // near-miss: closed by a record dated after the digest's day (a rebuild of an earlier day keeps it open)
            json!({"rec_id": format!("l{v}"), "text": format!("Approve the travel for {v}"), "role": "own", "band": "done",
                   "source": src(&run_doc, &today), "closure": {"state": "done", "doc_id": "zz-later", "date": format!("{year}-04-01")}}),
        ];
        if v % 2 == 1 {
            rows.reverse();
        }
        let records = vec![
            json!({"kind": "blocker", "status": "blocked", "text": format!("The rollout runbook waits on the security review {v}"), "source_doc": run_doc,
                   "owner_entity_id": "reader"}),
            json!({"kind": "decision", "status": "done", "text": format!("The team picked plan {v}"), "source_doc": run_doc, "owner_entity_id": "reader"}),
            // near-miss: a blocker on another person's item in another document
            json!({"kind": "blocker", "status": "blocked", "text": "Someone else's thing waits", "source_doc": other_doc, "owner_entity_id": "zed"}),
        ];
        World {
            today,
            prev,
            run_doc,
            old_doc,
            other_doc,
            asker,
            rows,
            records,
        }
    }

    fn inp(w: &World, priors: Vec<Prior>) -> Inputs {
        Inputs {
            asks: w.rows.clone(),
            records: w.records.clone(),
            person: "reader".into(),
            docs: [w.run_doc.clone(), w.other_doc.clone()].into_iter().collect(),
            revised: BTreeSet::new(),
            priors,
            today: w.today.clone(),
            upto: None,
            newest: BTreeMap::new(),
            escalation_lead: 3,
        }
    }

    /// SG-6, class `class_still_open_splits_recent_older_and_new_since_the_last_digest`: the Still-open line splits the overdue rows
    /// by ORD-1's `older_overdue` (more than 30 days late is older; exactly 30 is recent) and counts the recent rows that fell due
    /// since the last posted digest (`-days` <= the days since it); the clause is left out when that is 0, with no prior digest, or
    /// for a second digest the same day. Rows of other bands with a negative `days` (lapsed, answered, done) are not counted; the
    /// total stays recent + older. 6 worlds (2029-2031, invented wording, row order rotated).
    #[test]
    fn class_still_open_splits_recent_older_and_new_since_the_last_digest() {
        // (today, prior day or "", overdue days, undated n, waiting n, other-band days, want recent, older, since)
        type W<'a> = (
            &'a str,
            &'a str,
            &'a [i64],
            usize,
            usize,
            &'a [i64],
            usize,
            usize,
            usize,
        );
        let worlds: [W; 7] = [
            (
                "2029-04-16",
                "2029-04-13",
                &[-1, -2, -3, -4, -40],
                2,
                1,
                &[-2],
                4,
                1,
                3,
            ),
            (
                "2030-01-05",
                "2030-01-04",
                &[-1, -30, -31, -120],
                0,
                0,
                &[],
                2,
                2,
                1,
            ),
            (
                "2031-07-31",
                "2031-07-17",
                &[-14, -15, -29, -365],
                5,
                3,
                &[-10, -1],
                3,
                1,
                1,
            ),
            ("2029-11-02", "", &[-1, -2, -45], 1, 0, &[], 2, 1, 0),
            ("2030-06-09", "2030-06-09", &[-1, -5], 0, 2, &[-1], 2, 0, 0),
            (
                "2031-02-28",
                "2031-02-21",
                &[-8, -9, -31, -32],
                3,
                1,
                &[-3],
                2,
                2,
                0,
            ),
            ("2029-08-01", "2029-07-25", &[], 4, 0, &[-6], 0, 0, 0),
        ];
        for (i, (today, prior, od, und, wait, other, rec, old, since)) in worlds.iter().enumerate() {
            let mut asks: Vec<Value> = Vec::new();
            for (k, d) in od.iter().enumerate() {
                asks.push(json!({"rec_id": format!("o{i}{k}"), "band": "overdue", "days": d, "role": "own",
                                 "text": format!("Send the quillon tally {k}"), "source": {"doc_id": format!("tk-{i}{k}"), "date": "2029-01-01"}}));
            }
            for k in 0..*und {
                asks.push(json!({"rec_id": format!("u{i}{k}"), "band": "undated", "role": "own", "text": format!("Draft the varrow note {k}"),
                                 "source": {"doc_id": format!("ms-{i}{k}"), "date": "2029-01-01"}}));
            }
            for k in 0..*wait {
                asks.push(json!({"rec_id": format!("w{i}{k}"), "band": "waiting", "role": "waiting", "text": format!("Ysolde owes the brisket plan {k}"),
                                 "source": {"doc_id": format!("em-{i}{k}"), "date": "2029-01-01"}}));
            }
            for (k, d) in other.iter().enumerate() {
                let band = ["lapsed", "answered", "done"][k % 3];
                asks.push(json!({"rec_id": format!("x{i}{k}"), "band": band, "days": d, "role": "own", "text": format!("Old thing {k}"),
                                 "source": {"doc_id": format!("sl-{i}{k}"), "date": "2029-01-01"}}));
            }
            let n = asks.len().max(1);
            asks.rotate_left(i % n);
            let priors = if prior.is_empty() {
                Vec::new()
            } else {
                vec![Prior {
                    day: (*prior).to_string(),
                    ..Prior::default()
                }]
            };
            let inp = Inputs {
                asks,
                person: "reader".into(),
                today: (*today).to_string(),
                priors,
                ..Inputs::default()
            };
            let got = sections(&inp, &[], ACT_MAX, CHANGED_MAX).still_open;
            let clause = if *since > 0 {
                format!(" ({since} since the last digest)")
            } else {
                String::new()
            };
            assert_eq!(
                got,
                format!(
                    "Still open: {rec} overdue in the last 30 days{clause}, {old} older; {und} undated; {wait} waiting on others (tks_my_asks)."
                ),
                "world {i}"
            );
            assert_eq!(rec + old, od.len(), "world {i}");
        }
    }

    fn prior_of(day: &str, s: &Sections) -> Prior {
        Prior {
            day: day.to_string(),
            act: s.act_entries.clone(),
            changed: s.changed_keys.iter().cloned().collect(),
            lines: Vec::new(),
        }
    }

    /// DG-1/DG-2/DG-a/DG-b, class `class_digest_act_on_open_ranked`: "Act on" lists only open rows of the reader's, ranked due today >
    /// asked > blocked (blocker inline) > dated > rest; a row closed, answered, followed up or withdrawn is never in it; a row an
    /// earlier digest listed is not new again (a revision with a new `rec_id` included); an ask from a person repeats on a later day
    /// marked `(since D)` below new asks; a second run the same day with nothing new is `same_as_today`; a blocker on another
    /// person's item in another document is not used. 6 variants (names, wording, doc kind, years 2029-2031, row order).
    #[test]
    fn class_digest_act_on_open_ranked() {
        for v in 0..6 {
            let w = world(v);
            let s = sections(&inp(&w, Vec::new()), &[], ACT_MAX, CHANGED_MAX);
            let act = s.act_lines.join("\n");
            // due today first, then the ask, then the blocked own item; nothing closed
            assert_eq!(s.act_total, 3, "{v}: {act}");
            assert!(
                s.act_lines[0].contains("[due today] Send the budget numbers"),
                "{v}: {act}"
            );
            assert!(
                s.act_lines[1].contains("[asked]")
                    && s.act_lines[1].contains(&w.asker.split(", ").last().unwrap_or("").to_string()),
                "{v}: {act}"
            );
            assert!(
                s.act_lines[2].contains("[blocked] Ship the rollout runbook")
                    && s.act_lines[2].contains("(blocked: The rollout runbook waits"),
                "{v}: {act}"
            );
            for near in [
                "offsite",
                "vendor",
                "badge",
                "Book the room",
                "Prepare slides",
                "logs",
                "Approve the travel",
                "Cutover checkpoint",
            ] {
                assert!(!act.contains(near), "{v} {near}: {act}");
            }
            // what changed: the closure (an ask from a person first), the decision, the blocker, the withdrawn count last; the
            // follow-up and answer are closures too
            let ch = s.changed_lines.join("\n");
            assert!(
                s.changed_lines[0].starts_with("- ") && ch.contains("offsite"),
                "{v}: {ch}"
            );
            assert!(ch.contains("- decided: The team picked plan"), "{v}: {ch}");
            // the blocker is past the cut, still counted and recorded
            assert_eq!(s.changed_total, 6, "{v}: {ch}");
            assert!(s.changed_keys.iter().any(|k| k.starts_with("b|")), "{v}");
            assert!(
                s.changed_lines
                    .last()
                    .is_some_and(|l| l == "- 1 item(s) withdrawn by a later message"),
                "{v}: {ch}"
            );
            assert!(!ch.contains("Someone else's thing"), "{v}: {ch}");
            assert!(s.changed_lines.len() <= CHANGED_MAX);
            assert!(!s.same_as_today);
            // DG-C (D6F-2): the followed-up undated row is not in "Act on" but the default view lists it, so it is counted (was 2)
            assert_eq!(
                s.still_open,
                "Still open: 0 overdue in the last 30 days, 0 older; 3 undated; 1 waiting on others (tks_my_asks).",
                "{v}"
            );

            // a second run the same day, the document revised (new rec_ids), nothing new: same as today, nothing changed
            let mut w2 = world(v);
            for r in &mut w2.rows {
                let id = gs(r, "rec_id").to_string();
                r["rec_id"] = json!(format!("{id}-r2"));
            }
            let s2 = sections(&inp(&w2, vec![prior_of(&w.today, &s)]), &[], ACT_MAX, CHANGED_MAX);
            assert!(s2.same_as_today, "{v}: {:?}", s2.act_lines);
            assert!(s2.changed_lines.is_empty(), "{v}: {:?}", s2.changed_lines);
            // near-miss: the second run has one new ask: it posts, and the new ask is the only fresh row
            let mut w3 = world(v);
            w3.rows.push(json!({"rec_id": format!("z{v}"), "text": format!("{} asked for the {} numbers", w.asker, w.prev), "role": "addressee",
                                "asked_by": w.asker, "band": "undated", "source": {"doc_id": w.run_doc, "date": w.today}}));
            let s3 = sections(&inp(&w3, vec![prior_of(&w.today, &s)]), &[], ACT_MAX, CHANGED_MAX);
            assert!(!s3.same_as_today, "{v}");
            assert_eq!(
                s3.act_entries
                    .iter()
                    .filter(|e| gs(e, "since") == w.today && !s.act_entries.contains(e))
                    .count(),
                1,
                "{v}"
            );

            // the next day: the ask from a person repeats, marked since, below a new ask; the own item does not repeat
            let mut w4 = world(v);
            let next = format!(
                "{}-{:02}",
                &w.today[..7],
                w.today[8..].parse::<u32>().unwrap_or(1) + 1
            );
            w4.today.clone_from(&next);
            w4.rows
                .retain(|r| gs(r, "rec_id").starts_with('a') || gs(r, "rec_id").starts_with('o'));
            // near-miss: the same ask listed only by a digest from before digest-v2 is not carried
            let old = Prior {
                day: w.today.clone(),
                lines: w4
                    .rows
                    .iter()
                    .map(|r| {
                        format!(
                            "- no date: {} ({}, from {})",
                            short(gs(r, "text"), 90),
                            w.run_doc,
                            w.asker
                        )
                    })
                    .collect(),
                ..Default::default()
            };
            let s_old = sections(&inp(&w4, vec![old]), &[], ACT_MAX, CHANGED_MAX);
            assert_eq!(s_old.act_total, 0, "{v}: {:?}", s_old.act_lines);
            w4.rows.push(json!({"rec_id": format!("b{v}"), "text": format!("{} asked the reader to {} the hiring plan", w.asker, "read"),
                                "role": "addressee", "asked_by": w.asker, "band": "undated", "source": {"doc_id": w.run_doc, "date": next}}));
            let s4 = sections(&inp(&w4, vec![prior_of(&w.today, &s)]), &[], ACT_MAX, CHANGED_MAX);
            assert_eq!(s4.act_total, 2, "{v}: {:?}", s4.act_lines);
            assert!(
                s4.act_lines[0].contains("the hiring plan") && !s4.act_lines[0].contains("since"),
                "{v}: {:?}",
                s4.act_lines
            );
            assert!(
                s4.act_lines[1].contains(&format!("(since {})", w.today)),
                "{v}: {:?}",
                s4.act_lines
            );
            assert!(!s4.act_lines.join("\n").contains("Ship the rollout"), "{v}");
            // and once it is closed it is gone
            let mut w5 = world(v);
            w5.today.clone_from(&next);
            w5.rows.retain(|r| gs(r, "rec_id").starts_with('a'));
            w5.rows[0]["band"] = json!("done");
            w5.rows[0]["closure"] = json!({"state": "done", "doc_id": "x-other", "date": next});
            let s5 = sections(&inp(&w5, vec![prior_of(&w.today, &s)]), &[], ACT_MAX, CHANGED_MAX);
            assert_eq!(s5.act_total, 0, "{v}: {:?}", s5.act_lines);

            // a rebuild of an earlier day: the row closed after it is open, rows of later documents are left out
            let mut i = inp(&w, Vec::new());
            i.upto = Some(w.today.clone());
            let s6 = sections(&i, &[], ACT_MAX, CHANGED_MAX);
            assert!(
                s6.act_lines.join("\n").contains("Approve the travel"),
                "{v}: {:?}",
                s6.act_lines
            );
            let _ = &w.old_doc;
        }
    }

    /// D37 (digest-review), class `class_digest_what_changed_lists_rows_closed_by_their_own_revision`: a row of the reader's that a
    /// newer revision of its own document closed (a ticket resolved in its correspondence: band `done`, no closure record) is a
    /// "What changed" `done` row naming that document, when the document came in revised this run or an earlier digest listed the
    /// row; it is recorded under the same key as any closure, so the next digest does not repeat it. Variants: names, wording, doc
    /// kinds, years 2029-2031, row order, the row asked by a person or the reader's own, listed before or not; corpus growth: 0 / 20
    /// unrelated done rows of older documents. Near misses: the same row when its document is not one of the run's (closed earlier:
    /// nothing changed now); a document new this run that arrives already done and no digest listed (not a change for the reader);
    /// a waiting row (someone else's) closed the same way; a row with a closure record keeps its closure's document.
    #[test]
    fn class_digest_what_changed_lists_rows_closed_by_their_own_revision() {
        let names = [
            "Varga, Ines",
            "Ostrander, Kemal",
            "Achebe, Ruta",
            "Lindqvist, Pavo",
            "Brannigan, Tove",
            "Quill, Orsolya",
        ];
        let things = [
            "staging TLS certificate",
            "vault signing key",
            "audit log bucket",
            "build cache",
            "VPN profile",
            "backup tape",
        ];
        let kinds = ["tk", "em", "sl", "ms"];
        for growth in [0usize, 20] {
            for v in 0..6 {
                let year = 2029 + (v % 3);
                let today = format!("{year}-05-{:02}", 10 + v);
                let k = kinds[v % 4];
                let doc = format!("{k}-{year}0501-{v:02}");
                let fresh = format!("{}-{year}0510-{v:02}", kinds[(v + 1) % 4]);
                let asked = v % 2 == 0;
                let text = format!("Rowan rotates the {} by {today}.", things[v]);
                let mut row = json!({"rec_id": format!("t{v}-r2"), "text": text, "role": if asked { "owner" } else { "own" },
                                     "band": "done", "closure": null, "source": {"doc_id": doc, "date": today}});
                if asked {
                    row["asked_by"] = json!(names[v]);
                }
                let fresh_row = json!({"rec_id": format!("f{v}"), "text": format!("Rowan files the {} report.", things[v]), "role": "own",
                                       "band": "done", "source": {"doc_id": fresh, "date": today}});
                let waiting = json!({"rec_id": format!("w{v}"), "text": format!("Ivo renews the {} lease.", things[v]), "role": "waiting",
                                     "band": "done", "source": {"doc_id": doc, "date": today}});
                let with_record = json!({"rec_id": format!("c{v}"), "text": format!("Rowan answers {} about the offsite.", names[v]),
                                         "role": "addressee", "asked_by": names[v], "band": "done",
                                         "closure": {"state": "done", "doc_id": fresh, "date": today},
                                         "source": {"doc_id": format!("em-{year}0401-{v:02}"), "date": format!("{year}-04-01")}});
                let mut asks = vec![row.clone(), fresh_row, waiting, with_record];
                for g in 0..growth {
                    asks.push(json!({"rec_id": format!("g{g}"), "text": format!("Old filler task {g}"), "role": "own", "band": "done",
                                     "source": {"doc_id": format!("dd-{year}0101-{g:02}"), "date": format!("{year}-01-01")}}));
                }
                if v % 2 == 1 {
                    asks.reverse();
                }
                let listed_before = v % 3 == 0;
                let prior = Prior {
                    day: format!("{year}-05-{:02}", 9 + v),
                    act: vec![
                        json!({"key": key_of(&row), "rec_id": format!("t{v}-r1"), "asked": asked, "since": format!("{year}-05-01")}),
                    ],
                    ..Prior::default()
                };
                let mk = |docs: &[&str], revised: &[&str], priors: Vec<Prior>| Inputs {
                    asks: asks.clone(),
                    person: "reader".into(),
                    docs: docs.iter().map(|d| (*d).to_string()).collect(),
                    revised: revised.iter().map(|d| (*d).to_string()).collect(),
                    priors,
                    today: today.clone(),
                    ..Inputs::default()
                };
                let tag = format!("growth {growth} variant {v}");
                // the run brought the document in as a revision (listed before or not)
                let priors = if listed_before {
                    vec![prior.clone()]
                } else {
                    Vec::new()
                };
                let s = sections(&mk(&[&doc, &fresh], &[&doc], priors), &[], ACT_MAX, CHANGED_MAX);
                let ch = s.changed_lines.join("\n");
                let want = format!("- done: {} ({doc})", short(&text, 80));
                assert!(s.changed_lines.contains(&want), "{tag}: {ch}");
                assert!(
                    !ch.contains("report."),
                    "{tag}: a document that arrived done is not a change: {ch}"
                );
                assert!(!ch.contains("lease."), "{tag}: a waiting row: {ch}");
                assert!(
                    ch.contains(&format!("about the offsite. ({fresh})")),
                    "{tag}: closure record: {ch}"
                );
                assert!(!ch.contains("filler"), "{tag}: {ch}");
                assert!(s.changed_keys.contains(&format!("c|{}", key_of(&row))), "{tag}");
                // listed by an earlier digest, the document not marked revised (a source that cannot tell): still a change
                let s2 = sections(&mk(&[&doc], &[], vec![prior.clone()]), &[], ACT_MAX, CHANGED_MAX);
                assert!(s2.changed_lines.contains(&want), "{tag}: {:?}", s2.changed_lines);
                // the next digest (it recorded the key) does not repeat it
                let next = Prior {
                    day: today.clone(),
                    act: Vec::new(),
                    changed: s.changed_keys.iter().cloned().collect(),
                    lines: Vec::new(),
                };
                let s3 = sections(
                    &mk(&[&doc], &[&doc], vec![prior.clone(), next]),
                    &[],
                    ACT_MAX,
                    CHANGED_MAX,
                );
                assert!(
                    !s3.changed_lines.contains(&want),
                    "{tag}: repeated {:?}",
                    s3.changed_lines
                );
                // near miss: the document is not one of the run's
                let s4 = sections(
                    &mk(&[&fresh], &[], vec![prior.clone()]),
                    &[],
                    ACT_MAX,
                    CHANGED_MAX,
                );
                assert!(
                    !s4.changed_lines.join("\n").contains(things[v]),
                    "{tag}: {:?}",
                    s4.changed_lines
                );
                // near miss: new this run, not revised, never listed
                let s5 = sections(&mk(&[&doc], &[], Vec::new()), &[], ACT_MAX, CHANGED_MAX);
                assert!(
                    !s5.changed_lines.join("\n").contains(things[v]),
                    "{tag}: {:?}",
                    s5.changed_lines
                );
                // the closed row is never in "Act on"
                assert!(
                    !s.act_lines.join("\n").contains(things[v]),
                    "{tag}: {:?}",
                    s.act_lines
                );
            }
        }
    }

    /// The old-format lines of a digest from before digest-v2 are matched; such a row is not new again and is never carried (DG-b).
    #[test]
    fn class_digest_prior_old_lines() {
        for v in 0..6 {
            let w = world(v);
            let a = &w
                .rows
                .iter()
                .find(|r| gs(r, "rec_id").starts_with('a'))
                .cloned()
                .unwrap_or_default();
            let line = format!(
                "- no date: {} ({}, from {})",
                short(gs(a, "text"), 90),
                w.run_doc,
                w.asker
            );
            let p = Prior {
                day: w.prev.clone(),
                lines: vec![line.clone()],
                ..Default::default()
            };
            // listed (so not new again), never carried
            assert_eq!(p.listed(a), Some((w.prev.clone(), false)), "{v}");
            // near-misses: the same text from another document; a header line
            let mut b = a.clone();
            b["source"]["doc_id"] = json!("zz-1");
            assert_eq!(p.listed(&b), None, "{v}");
            let p2 = Prior {
                day: w.prev.clone(),
                lines: vec![format!("TKS daily {} ({})", short(gs(a, "text"), 90), w.run_doc)],
                ..Default::default()
            };
            assert_eq!(p2.listed(a), None, "{v}");
            assert_eq!(person_name(&w.asker).split(' ').count(), 2);
        }
    }

    /// debt-pass5 G-5: a digest from before digest-v2 lists a row when one of its lines is a `- ` line holding `(<doc>` and the row's
    /// text (90 characters); the old code tested `(<doc>` a second time on the line it had found, always true. This pins `listed` on
    /// that branch to the definition over lines that hold the document, the text, both or neither, a header line, an empty document,
    /// and a text that itself holds `(<doc>`.
    #[test]
    fn old_format_listed_is_its_definition() {
        let rows = [
            json!({"rec_id": "r1", "text": "Send the vault plan to Oriel", "source": {"doc_id": "em-20300114-01"}}),
            json!({"rec_id": "r2", "text": "Review (em-20300114-01 notes)", "source": {"doc_id": "em-20300114-01"}}),
            json!({"rec_id": "r3", "text": "Book the Tessaly offsite", "source": {"doc_id": ""}}),
            json!({"rec_id": "r4", "text": "Renew the Quarn lease", "source": {"doc_id": "tk-20291203-02"}}),
        ];
        let line_sets: Vec<Vec<String>> = vec![
            vec![],
            vec!["- no date: Send the vault plan to Oriel (em-20300114-01, from Ada Venn)".into()],
            vec!["- no date: Send the vault plan to Oriel (em-20300114-02)".into()],
            vec!["TKS daily: Send the vault plan to Oriel (em-20300114-01)".into()],
            vec![
                "- 2030-01-15: Renew the Quarn lease (tk-20291203-02)".into(),
                "- x (em-20300114-01)".into(),
            ],
            vec!["- no date: Review (em-20300114-01 notes)".into()],
            vec![
                "- no date: Book the Tessaly offsite ()".into(),
                "- no date: Book the Tessaly offsite (".into(),
            ],
            vec![
                "- other (em-20300114-01)".into(),
                "- no date: Renew the Quarn lease (tk-20291203-0".into(),
            ],
        ];
        for lines in &line_sets {
            let p = Prior {
                day: "2030-01-16".into(),
                lines: lines.clone(),
                ..Default::default()
            };
            for x in &rows {
                let (doc, text) = (doc_of(x), short(gs(x, "text"), 90));
                let want = lines
                    .iter()
                    .any(|l| {
                        l.starts_with("- ")
                            && !doc.is_empty()
                            && l.contains(&format!("({doc}"))
                            && l.contains(&text)
                    })
                    .then(|| ("2030-01-16".to_string(), false));
                assert_eq!(p.listed(x), want, "{lines:?} {x}");
            }
        }
    }

    /// D47, class `class_digest_warns_before_escalation`: an open ask with `escalates` leads "Act on" from the day its escalation is
    /// within the lead (`poc.asks.escalation_lead_days`, 3 by default: days 4..7 of a 7-day window, and after), with
    /// `[escalates <day> to <whom>] <text> (<doc>, from <sender>)`; an ask a later message reports escalated is first of all; a
    /// done ask is not shown; before the lead it is no escalation line. Names, years and the competing rows vary per variant.
    #[test]
    fn class_digest_warns_before_escalation() {
        let mut bad = Vec::new();
        let systems = [
            "Access Review System",
            "Halyard Compliance Bot",
            "Grant Desk",
            "Wexmoor Security Desk",
            "Lockbox Notices",
            "Saltreed Review Robot",
        ];
        let whom = [
            "the skip-level manager",
            "Oriel Vance",
            "the program office",
            "your director",
            "the security council",
            "the review board",
        ];
        for v in 0..6usize {
            let year = 2029 + (v % 3);
            let lead: i64 = if v == 5 { 5 } else { 3 };
            let d = |n: u32| format!("{year}-04-{n:02}");
            let tdoc = format!("tk-{year}0401-{v:02}");
            for today_n in 1..=9u32 {
                let today = d(today_n);
                let src = |doc: &str, day: &str| json!({"doc_id": doc, "date": day});
                let mut rows = vec![
                    json!({"rec_id": format!("e{v}"), "text": format!("Acknowledge access review {v}"), "role": "addressee", "status": "open",
                           "asked_by": systems[v], "band": "upcoming", "due": d(8), "source": src(&tdoc, &d(1)),
                           "escalates": {"to": whom[v], "at": d(8), "doc_id": tdoc}}),
                    // competing rows: due today, asked by a person
                    json!({"rec_id": format!("t{v}"), "text": format!("Send the numbers {v}"), "role": "own", "status": "open", "band": "due_soon",
                           "due": today, "source": src("em-old", &d(1))}),
                    json!({"rec_id": format!("a{v}"), "text": format!("Review plan {v}"), "role": "addressee", "status": "open", "asked_by": "Pike, Dana",
                           "band": "undated", "source": src(&format!("sl-{year}04{today_n:02}"), &today)}),
                    // near miss: a done ask that escalates
                    json!({"rec_id": format!("x{v}"), "text": format!("Old acknowledgement {v}"), "role": "addressee", "status": "done", "band": "done",
                           "asked_by": systems[v], "due": d(8), "source": src(&tdoc, &d(1)),
                           "escalates": {"to": whom[v], "at": d(8), "doc_id": tdoc}, "closure": {"state": "done", "doc_id": tdoc, "date": d(2)}}),
                ];
                let escalated = v == 3 && today_n >= 2;
                if escalated {
                    rows.push(json!({"rec_id": format!("z{v}"), "text": format!("Acknowledge key rotation {v}"), "role": "addressee", "status": "open",
                        "asked_by": systems[v], "band": "upcoming", "due": d(9), "source": src("tk-other", &d(1)),
                        "escalates": {"to": whom[v], "at": d(9), "doc_id": "tk-other"},
                        "escalated": {"at": d(2), "doc_id": "sl-mgr", "docs": ["sl-mgr"]}}));
                }
                if v % 2 == 1 {
                    rows.reverse();
                }
                let inp = Inputs {
                    asks: rows,
                    person: "reader".into(),
                    docs: [format!("sl-{year}04{today_n:02}")].into_iter().collect(),
                    today: today.clone(),
                    escalation_lead: lead,
                    ..Inputs::default()
                };
                let s = sections(&inp, &[], ACT_MAX, CHANGED_MAX);
                let first = s.act_lines.first().cloned().unwrap_or_default();
                let line_e = s
                    .act_lines
                    .iter()
                    .find(|l| l.contains(&format!("Acknowledge access review {v}")));
                let within = 8 - i64::from(today_n) <= lead;
                if escalated {
                    if !first.starts_with(&format!("1. [escalated {} to {}]", d(2), whom[v])) {
                        bad.push(format!("v{v} {today}: escalated not first: {:?}", s.act_lines));
                    }
                } else if within
                    && !first.starts_with(&format!(
                        "1. [escalates {} to {}] Acknowledge access review {v}",
                        d(8),
                        whom[v]
                    ))
                {
                    bad.push(format!("v{v} {today}: not first: {:?}", s.act_lines));
                }
                if within
                    && !line_e
                        .is_some_and(|l| l.ends_with(&format!("({tdoc}, from {})", person_name(systems[v]))))
                {
                    bad.push(format!("v{v} {today}: line {line_e:?}"));
                }
                if !within && line_e.is_some_and(|l| l.contains("[escalates")) {
                    bad.push(format!(
                        "v{v} {today}: escalation line before the lead: {line_e:?}"
                    ));
                }
                if s.act_lines.iter().any(|l| l.contains("Old acknowledgement")) {
                    bad.push(format!("v{v} {today}: done ask shown"));
                }
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }
}
