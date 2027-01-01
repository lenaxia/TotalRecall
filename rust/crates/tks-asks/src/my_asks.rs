//! The my-open-asks view (port of `tks/my_asks.py`, decisions AS-6, HY-3, SJ-6): what other people asked the workspace owner (or
//! any person) to do, one row per ask, newest record decides, requests only, banded against `as_of`, paged by a cursor and a byte
//! budget. This module is the pure part over the rows `commitments.query(for_person=..., order="due")` returns; the store-backed
//! wrapper is [`crate::view::commitments_asks`].

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{Map, Value, json};
use tks_textnorm::loose_key;

use crate::addressee::is_open;
use crate::py::{Rx, casefold, cslice, plen, split_ws};
use tks_core::SortDyn;

mod band;

/// The bands in listing order. `lapsed` (AC-6: a short-horizon chat or meeting promise whose window passed) comes right below
/// `overdue`; `answered` (AC-1c: the reader replied later in the ask's thread) and `involves` (AC-2: someone else's action that only
/// names the reader, a group ask, a conditional or unassigned owner; AC-7: another person's suggestion) come after the reader's own open
/// bands.
pub const BANDS: [&str; 9] = [
    "overdue", "lapsed", "due_soon", "upcoming", "undated", "answered", "involves", "stale", "done",
];
/// AW-1: the band of the open actions of other people that the reader requested; listed only with `include_waiting`, never counted
/// otherwise (so the default answer is unchanged).
pub const WAITING: &str = "waiting";
/// The listing order with [`WAITING`] after the bands of the reader's own asks.
pub const ORDER: [&str; 10] = [
    "overdue", "lapsed", "due_soon", "upcoming", "undated", "answered", "involves", WAITING, "stale", "done",
];
pub const SOON_DAYS: i64 = 7;
/// ORD-1 (stale-asks): an `overdue` row due more than this many days before `as_of` is listed after the `undated` rows, under an
/// `older than 30 days` heading; nothing is hidden and every count is unchanged.
pub const OLDER_DAYS: i64 = 30;
pub const DEFAULT_LIMIT: usize = 30;
/// The rows of one page, JSON; the MCP surface caps a whole answer at 30 KB.
pub const DEFAULT_MAX_BYTES: usize = 12_000;
pub const MAX_BYTES: usize = 28_000;
pub const TEXT_CHARS: usize = 300;
pub const QUOTE_CHARS: usize = 400;
/// `tks.commitment_fix`: rows hidden by default.
pub const HIDE_FLAGS: [&str; 2] = ["stale", "duplicate"];
/// `tks.commitment_fix.STALE_AFTER_DAYS`: an open item whose time is a year past is not current.
pub const STALE_AFTER_DAYS: i64 = 365;

static REQUEST_CUES: Rx = Rx::new(
    r"\b(?:can|could|would|will)\s+you\b|\bplease\b|\bneeds?\s+(?:you|your)\b|\bkindly\b|\bwould\s+you\s+be\s+able\b|\bwhen\s+you\s+get\s+a\s+chance\b",
    true,
);
static ASKED: Rx = Rx::new(
    r"\b(?:asked|asks|requested|requests|wants|needs|is\s+waiting\s+on|waiting\s+for)\s+(?P<who>@?[\w.'-]+(?:\s+[A-Z][\w'-]+)?)\s+(?:to|for)\b",
    false,
);
static WAS_ASKED: Rx = Rx::new(r"\b(?:was|has\s+been|were)\s+(?:asked|requested)\s+to\b", true);
pub(crate) static FROM: Rx = Rx::new(r"^from\s*:\s*(.+)$", true);

/// Days since 0000-03-01 of a proleptic Gregorian `YYYY-MM-DD` (`date.fromisoformat`); `None` when it is not a valid date.
#[must_use]
pub fn day_number(iso: &str) -> Option<i64> {
    let s = iso;
    let bytes = s.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' || !s.is_ascii() {
        return None;
    }
    let y: i64 = s[..4].parse().ok()?;
    let m: i64 = s[5..7].parse().ok()?;
    let d: i64 = s[8..10].parse().ok()?;
    if !s[..4].bytes().all(|c| c.is_ascii_digit())
        || !s[5..7].bytes().all(|c| c.is_ascii_digit())
        || !s[8..10].bytes().all(|c| c.is_ascii_digit())
        || y < 1
        || !(1..=12).contains(&m)
    {
        return None;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let dim = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if d < 1 || d > dim[usize::try_from(m - 1).ok()?] {
        return None;
    }
    let (yy, mm) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * mm + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe)
}

fn d10(s: Option<&str>) -> Option<i64> {
    s.filter(|x| !x.is_empty())
        .and_then(|x| day_number(&cslice(x, 0, 10)))
}

/// `(band, days from as_of to the due day; negative when late; None undated)`. A finished record is `done`, never late.
#[must_use]
pub fn band_of(
    status: &str,
    due: Option<&str>,
    due_end: Option<&str>,
    as_of: i64,
) -> (&'static str, Option<i64>) {
    let due = due.filter(|x| !x.is_empty());
    if !is_open(Some(status)) {
        return ("done", d10(due).map(|d| d - as_of));
    }
    let Some(first) = d10(due) else {
        return ("undated", None);
    };
    let last = d10(due_end.filter(|x| !x.is_empty()).or(due)).unwrap_or(first);
    let days = first - as_of;
    if last < as_of {
        return ("overdue", Some(last - as_of));
    }
    if days <= SOON_DAYS {
        return ("due_soon", Some(days));
    }
    ("upcoming", Some(days))
}

/// The commitments-fix rule (CF-6): the last due day, else the newest record's date, more than [`STALE_AFTER_DAYS`] before `as_of`.
#[must_use]
pub fn is_stale(due: Option<&str>, due_end: Option<&str>, observed: Option<&str>, as_of: i64) -> bool {
    let day = [due_end, due, observed]
        .into_iter()
        .flatten()
        .find(|x| !x.is_empty())
        .unwrap_or("");
    let day = cslice(day, 0, 10);
    if day.is_empty() {
        return false;
    }
    day_number(&day).is_some_and(|d| as_of - d > STALE_AFTER_DAYS)
}

/// `"".join(chr(0x10FFFF - ord(c)) for c in s)` as a sort key ("descending" on a string).
fn neg(s: &str) -> Vec<u32> {
    s.chars().map(|c| 0x0010_FFFF - u32::from(c)).collect()
}

/// Is the record a request to the person? `is_me(surface)` names the person.
pub fn asked_of(row: &Value, is_me: &dyn Fn(&str) -> bool) -> bool {
    if row.get("role").and_then(Value::as_str) == Some("addressee") {
        return true;
    }
    // PH-2: someone else asks the reader's leave to try, test or use something of theirs (`was wondering if I could borrow your rig for a run`)
    if ["stated_by", "asked_by"]
        .iter()
        .find_map(|k| {
            row.get(*k)
                .and_then(Value::as_str)
                .filter(|b| !b.trim().is_empty())
        })
        .is_some_and(|b| !is_me(b))
        && crate::handoff::asks_to_try(row.get("quote").and_then(Value::as_str).unwrap_or(""))
    {
        return true;
    }
    for k in ["quote", "text"] {
        let t = row.get(k).and_then(Value::as_str).unwrap_or("");
        if REQUEST_CUES.found(t) || WAS_ASKED.found(t) {
            return true;
        }
        let tc = crate::py::chars(t);
        let re = ASKED.get();
        for m in re.find_all(&tc) {
            let who0 = re.named(&tc, &m, "who").unwrap_or_default();
            let who = who0.trim_start_matches('@');
            let parts = split_ws(who);
            if is_me(who)
                || (parts.len() == 2 && is_me(parts[0]))
                || ["you", "me"].contains(&casefold(who).as_str())
            {
                return true;
            }
        }
    }
    false
}

fn cut(v: &Value, n: usize) -> Value {
    match v.as_str() {
        Some(s) if plen(s) > n => {
            let head = cslice(s, 0, n - 3);
            Value::String(format!("{}...", head.trim_end_matches(tks_textnorm::is_py_space)))
        }
        _ => v.clone(),
    }
}

/// `json.dumps(v, ensure_ascii=False)` (separators `", "` and `": "`, insertion order).
#[must_use]
pub fn dumps_default(v: &Value) -> String {
    fn esc(s: &str, out: &mut String) {
        use std::fmt::Write as _;
        out.push('"');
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
    }
    fn go(v: &Value, out: &mut String) {
        match v {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Number(n) => {
                if n.is_f64() {
                    out.push_str(&tks_core::pyval::py_float_repr(n.as_f64().unwrap_or(0.0)));
                } else {
                    out.push_str(&n.to_string());
                }
            }
            Value::String(s) => esc(s, out),
            Value::Array(a) => {
                out.push('[');
                for (i, x) in a.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    go(x, out);
                }
                out.push(']');
            }
            Value::Object(m) => {
                out.push('{');
                for (i, (k, x)) in m.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    esc(k, out);
                    out.push_str(": ");
                    go(x, out);
                }
                out.push('}');
            }
        }
    }
    let mut out = String::new();
    go(v, &mut out);
    out
}

/// DG-C: the roles of a row that is the reader's (own, addressee, owner): not a waiting row.
pub const MINE: [&str; 3] = ["own", "addressee", "owner"];

/// DG-C: the closure states after which the reader has nothing to do now (DG-2): done, answered, followed up, withdrawn.
pub const SETTLING: [&str; 4] = ["done", "answered", "followed_up", "withdrawn"];

/// Whether a view with `opts` lists the rows of `band`: the one rule of which bands a view lists. [`view_all`] filters with it;
/// [`listed_by_default`] is it with every flag off.
#[must_use]
pub fn band_listed(band: &str, opts: &Opts) -> bool {
    flags_list(
        band,
        opts.include_done,
        opts.include_stale,
        opts.include_involved,
        opts.include_lapsed,
        opts.include_waiting,
    )
}

/// [`band_listed`] over the flags alone.
#[allow(clippy::fn_params_excessive_bools)] // the view's flags
fn flags_list(band: &str, done: bool, stale: bool, involved: bool, lapsed: bool, waiting: bool) -> bool {
    (band != "done" || done)
        && (band != "stale" || stale)
        && (band != "involves" || involved)
        && (band != "lapsed" || lapsed)
        && (band != WAITING || waiting)
}

/// DG-C (debt5-fix D6F-2, DGC-2): does the DEFAULT `my_asks` view (no `include_*` flag) list the rows of `band`? [`band_listed`]
/// with every flag off, so a new band is listed and counted by one rule: `overdue`, `due_soon`, `upcoming`, `undated` and `answered` today;
/// `done`, `stale`, `involves`, `lapsed` and [`WAITING`] each need their flag. Every row of a listed band is in, whatever its
/// closure: an `answered` row and a `followed_up` row in its date band are listed. Readers: [`needs_action`], the header of
/// [`render`] for a result without `listed`, and the daily digest's "Still open" counts (`tks-agent` `digest`), so the line that
/// cites `tks_my_asks` counts what it lists.
#[must_use]
pub fn listed_by_default(band: &str) -> bool {
    flags_list(band, false, false, false, false, false)
}

fn row_str<'a>(row: &'a Value, k: &str) -> &'a str {
    row.get(k).and_then(Value::as_str).unwrap_or("")
}

/// DG-2: the row is settled as of `as_of` (`None`: every record the store holds): band `done` or `answered`, or a [`SETTLING`]
/// closure, by a record dated on or before `as_of` (a closure without a date counts).
#[must_use]
pub fn settled(row: &Value, as_of: Option<&str>) -> bool {
    let c = row.get("closure");
    let state = c.map_or("", |c| row_str(c, "state"));
    let dated_ok = c
        .map(|c| row_str(c, "date"))
        .filter(|d| !d.is_empty())
        .is_none_or(|d| as_of.is_none_or(|a| d.get(..10).unwrap_or(d) <= a));
    let band = row_str(row, "band");
    dated_ok && (band == "done" || band == "answered" || SETTLING.contains(&state))
}

/// DG-C (D6F-2), stricter than [`listed_by_default`]: the row needs an action of the reader NOW. It is the reader's ([`MINE`]), the default
/// view lists it (or its band is `done` by a record after `as_of`: a rebuild of an earlier day reads today's store), and it is not
/// [`settled`]. So an `answered` row and a `followed_up` row are listed but need no action: the reader replied, or the thread moved on
/// after the ask (DG-2, kept on purpose). Reader: the daily digest's "Act on" (`tks-agent` `digest`).
#[must_use]
pub fn needs_action(row: &Value, as_of: Option<&str>) -> bool {
    MINE.contains(&row_str(row, "role"))
        && (listed_by_default(row_str(row, "band")) || row_str(row, "band") == "done")
        && !settled(row, as_of)
}

/// The options of one view call (already checked).
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // the request's flags
pub struct Opts {
    pub include_done: bool,
    pub include_stale: bool,
    pub include_own: bool,
    /// AC-2: list the asks that only involve the reader (band `involves`)
    pub include_involved: bool,
    /// AC-6: list the short-horizon chat and meeting promises whose window passed (band `lapsed`)
    pub include_lapsed: bool,
    /// AW-1: list the open actions of other people that the reader requested (band `waiting`); the caller adds their rows to `found`
    /// marked `_waiting` only when this is set
    pub include_waiting: bool,
    pub limit: usize,
    pub offset: usize,
    pub budget: usize,
}

/// What the store shows about one ask beyond its own records (AC-1..AC-3), derived when the view is built: [`crate::evidence`].
#[derive(Debug, Clone, Default)]
pub struct Derived {
    /// AC-2: `{reason, owner?, evidence}` when the ask is not the reader's own
    pub involves: Option<Value>,
    /// AC-1a/b: the later record that shows it done (`closure` provenance)
    pub done: Option<Value>,
    /// AC-1d: the later meetings with the people it names (`closure` state `partial`)
    pub partial: Option<Value>,
    /// AC-3: the due date a later record moved it to, `{due, due_end, due_display, due_confidence, history}`
    pub due: Option<Value>,
    /// AC-2: the owner takes it only if nobody else does (`if no other engineer is available`)
    pub conditional: bool,
    /// AC-8: the reader's later message in the same conversation, or the meeting held, that answers the promise (`closure` state
    /// `answered`)
    pub answered: Option<Value>,
    /// AC-6: the short-horizon window of a chat or meeting promise with no later sign it is still open: its provenance with
    /// `window_end`; the view moves the ask to `lapsed` when the window ended more than the grace period before `as_of`
    pub lapse: Option<Value>,
    /// A6-4: the ask's document is a chat conversation (an answer given there is the deliverable of a question)
    pub chat: bool,
    /// A6b-1: the stems of the reader's name forms, left out when a later statement is compared with a question
    pub reader_words: BTreeSet<String>,
    /// A6b-1: the ask was put by another person (it names who asked, and the reader did not write it)
    pub asked_by_other: bool,
}

/// AP-1: records that are one ask although their text and quote differ (the steps of one assignment, the branches of one request, a
/// meeting's narrative restating its action list), and the records a group of them should be headed by when their dates tie (a
/// meeting's own action-list line, an assignment's first step).
#[derive(Debug, Clone, Default)]
pub struct Joins {
    pub pairs: Vec<(String, String)>,
    pub prefer: BTreeSet<String>,
    /// the steps of a joined list that still have to be done when an earlier step is done (every step but a branch on its outcome:
    /// `If it fails again, ...`); a joined assignment with such a step open stays open
    pub steps: BTreeSet<String>,
}

/// The source of [`Derived`] for an ask: its listed head and the record ids of the group.
pub trait Derive {
    fn derive(&self, head: &Map<String, Value>, ids: &[String]) -> Derived;
    /// AP-1: the records of `found` that are one ask (none by default).
    fn joins(&self, _found: &[Value]) -> Joins {
        Joins::default()
    }
    /// DP-1: two records of two documents that name different objects (people, ids, accounts, regions:
    /// [`crate::objects::differ`]) are two asks however alike they read (never by default).
    fn distinct(&self, _a: &str, _b: &str) -> bool {
        false
    }
    /// A6b-5: the thread closure of the first of `copies` (records the corrections hid as copies of the ask, in other documents) that
    /// the reader answered in its own thread (none by default).
    fn copy_closure(&self, _copies: &[String]) -> Option<Value> {
        None
    }
    /// AW-1: what closes a request the reader is waiting on (its owner's later finished record of the item, the owner's answer in the
    /// request's thread), as a `closure` provenance; none by default.
    fn waiting(&self, _head: &Map<String, Value>, _ids: &[String]) -> Option<Value> {
        None
    }
    /// D47: the deadline-with-a-consequence of an open ask, `{due, escalates: {to, at, doc_id}, escalated?: {at, doc_id, docs}}`
    /// ([`tks_pull::automation::escalation_clause`]); none by default.
    fn escalation(&self, _head: &Map<String, Value>, _ids: &[String]) -> Option<Value> {
        None
    }
    /// XD-2: the reader's own promise stored done whose document shows no completion (a wait reported after it, nothing finished, no
    /// later document closing it): its `closure` provenance (state `open`); none by default.
    fn not_shown_done(&self, _head: &Map<String, Value>, _ids: &[String]) -> Option<Value> {
        None
    }
    /// AF3-5: may two records whose quotes are identical (after loose normalisation) be one ask? Always by default (the pure view, the
    /// conformance cases); the store's answer reads their documents.
    fn quote_join(&self, _a: &str, _b: &str) -> bool {
        true
    }
}

/// No derived state (the pure view, the conformance cases).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoDerive;

impl Derive for NoDerive {
    fn derive(&self, _: &Map<String, Value>, _: &[String]) -> Derived {
        Derived::default()
    }
}

/// One record of an ask (`row` of the reference) plus the fields the grouping reads.
#[derive(Debug, Clone)]
struct Rec {
    out: Map<String, Value>,
    flags: BTreeSet<String>,
    /// the reader wrote the message that holds the quote (a thread document), when known
    by_reader: Option<bool>,
    /// AW-1: another person's open action the reader requested (`_waiting` on the query row)
    waiting: bool,
}

impl Rec {
    fn s(&self, k: &str) -> Option<&str> {
        self.out.get(k).and_then(Value::as_str)
    }
    fn due(&self) -> bool {
        self.s("due").is_some_and(|x| !x.is_empty())
    }
}

struct Groups {
    parent: HashMap<String, String>,
}

impl Groups {
    fn find(&mut self, x: &str) -> String {
        let mut x = x.to_string();
        loop {
            let p = self.parent.entry(x.clone()).or_insert_with(|| x.clone()).clone();
            if p == x {
                return x;
            }
            let gp = self.parent.get(&p).cloned().unwrap_or_else(|| p.clone());
            self.parent.insert(x.clone(), gp.clone());
            x = gp;
        }
    }
    fn join(&mut self, a: &str, b: &str) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            let (hi, lo) = if ra > rb { (ra, rb) } else { (rb, ra) };
            self.parent.insert(hi, lo);
        }
    }
}

/// The view over the matching records `found` (every status, `commitments.query` rows). `me`: the person's entity ids;
/// `is_me(surface)`; `asker(row)`: who asked when the row has no `stated_by` (a message's sender, a ticket's requester).
/// -> `(asks page, counts, total, collapsed, truncated, next_cursor, own)` as the reference's result fields. Test-only (simp-g-fix
/// G-7): the view reads [`view_all`] and [`page`].
#[cfg(test)]
pub fn view(
    found: &[Value],
    me: &BTreeSet<String>,
    is_me: &dyn Fn(&str) -> bool,
    asker_of: &dyn Fn(&Value) -> Option<String>,
    as_of: i64,
    opts: &Opts,
) -> Map<String, Value> {
    view_with(
        found,
        me,
        is_me,
        asker_of,
        as_of,
        opts,
        &BTreeMap::new(),
        &NoDerive,
    )
}

/// [`view`] with `hidden_copies`: per record id, the rows the commitment corrections hid as its duplicates (`duplicate_of` it); an ask
/// lists them among its `copies`, so an ask stated again in a later document is one ask with every place it was made (QB-1).
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn view_with(
    found: &[Value],
    me: &BTreeSet<String>,
    is_me: &dyn Fn(&str) -> bool,
    asker_of: &dyn Fn(&Value) -> Option<String>,
    as_of: i64,
    opts: &Opts,
    hidden_copies: &BTreeMap<String, Vec<String>>,
    derive: &dyn Derive,
) -> Map<String, Value> {
    page(
        &view_all(found, me, is_me, asker_of, as_of, opts, hidden_copies, derive),
        opts,
    )
}

/// Every ask a view lists, in its order, before a page is cut (CO-3): what `view_with` works out from the rows, which depends on
/// the rows, the reader and the `include_*` options of [`Opts`] and never on `offset`, `limit` or `budget`.
#[derive(Debug, Clone)]
pub struct Listed {
    shown: Vec<Map<String, Value>>,
    counts: Map<String, Value>,
    bands: Value,
    own_n: usize,
    /// ORD-1: the listed `overdue` rows due more than [`OLDER_DAYS`] ago
    older_n: usize,
}

/// The asks of `view_with` before paging; [`page`] cuts one page of them.
#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
pub fn view_all(
    found: &[Value],
    me: &BTreeSet<String>,
    is_me: &dyn Fn(&str) -> bool,
    asker_of: &dyn Fn(&Value) -> Option<String>,
    as_of: i64,
    opts: &Opts,
    hidden_copies: &BTreeMap<String, Vec<String>>,
    derive: &dyn Derive,
) -> Listed {
    let mut rows: BTreeMap<String, Rec> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut uf = Groups {
        parent: HashMap::new(),
    };
    // the records seen per loose key: a text key joins the first, a quote key every earlier record the store allows (AF3-5)
    let mut keys: HashMap<(char, String), Vec<String>> = HashMap::new();
    let mut wait_dups: Vec<Rec> = Vec::new();
    for r in found {
        let g = |k: &str| r.get(k).cloned().unwrap_or(Value::Null);
        let rid = r.get("rec_id").and_then(Value::as_str).unwrap_or("").to_string();
        // D49: a stored `stated_by` that is a machine identity names nobody; the item's own readable requester stands for it
        let stated = r
            .get("stated_by")
            .and_then(Value::as_str)
            .filter(|x| !x.is_empty())
            .map(str::to_string);
        let mut asked = match stated {
            Some(s) if crate::requester::is_machine_identity(&s) => {
                asker_of(r).or_else(|| crate::requester::readable([Some(s)]))
            }
            Some(s) => Some(s),
            None => asker_of(r),
        };
        if asked.as_deref().is_some_and(|a| !a.is_empty() && is_me(a)) {
            asked = None;
        }
        let role = if r
            .get("addressee")
            .and_then(Value::as_str)
            .is_some_and(|a| me.contains(a))
        {
            "addressee"
        } else {
            "owner"
        };
        let mut out = Map::new();
        for k in [
            "rec_id",
            "kind",
            "status",
            "text",
            "quote",
            "due",
            "due_end",
            "due_display",
            "due_confidence",
        ] {
            out.insert(k.into(), g(k));
        }
        out.insert("role".into(), json!(role));
        out.insert("asked_by".into(), asked.map_or(Value::Null, Value::String));
        out.insert("observed_at".into(), g("observed_at"));
        out.insert(
            "source".into(),
            json!({"doc_id": g("source_doc"), "title": g("doc_title"), "date": g("doc_date")}),
        );
        if let Some(c) = r.get("closure").filter(|c| c.is_object()) {
            out.insert("closure".into(), c.clone());
        }
        if let Some(f) = r
            .get("flags")
            .filter(|f| f.as_array().is_some_and(|a| !a.is_empty()))
        {
            out.insert("flags".into(), f.clone()); // RAS-4: the document's flags
        }
        let flags = r
            .get("_flags")
            .and_then(Value::as_str)
            .unwrap_or("")
            .split(',')
            .filter(|x| !x.is_empty())
            .map(str::to_string)
            .collect();
        if !rows.contains_key(&rid) {
            order.push(rid.clone());
        }
        let by_reader = r.get("_by_reader").and_then(Value::as_bool);
        let waiting = r.get("_waiting").and_then(Value::as_bool) == Some(true);
        if waiting {
            out.insert("owner".into(), g("owner_surface")); // AW-1: who the reader waits on
            if rows.contains_key(&rid) {
                // also a row of the reader's own view: a request of theirs only if that view lists it nowhere (decided after it)
                wait_dups.push(Rec {
                    out,
                    flags: BTreeSet::new(),
                    by_reader: None,
                    waiting: true,
                });
                continue;
            }
        }
        rows.insert(
            rid.clone(),
            Rec {
                out,
                flags,
                by_reader,
                waiting,
            },
        );
        // AW-1: a request the reader waits on is never one ask with the reader's own records (its own key space)
        let tq = if waiting {
            [('w', "text"), ('x', "quote")]
        } else {
            [('t', "text"), ('q', "quote")]
        };
        for (t, field) in tq {
            let k = loose_key(r.get(field).and_then(Value::as_str).unwrap_or(""), false);
            if !k.is_empty() {
                let key = (t, k);
                if let Some(seen) = keys.get_mut(&key) {
                    if matches!(t, 'q' | 'x') {
                        for first in seen.iter() {
                            if derive.quote_join(first, &rid) && !derive.distinct(first, &rid) {
                                uf.join(first, &rid);
                            }
                        }
                    } else if !derive.distinct(&seen[0], &rid) {
                        uf.join(&seen[0], &rid);
                    }
                    seen.push(rid.clone());
                } else {
                    keys.insert(key, vec![rid.clone()]);
                }
                uf.find(&rid);
            }
        }
    }
    // AP-1: records the store shows to be one ask
    let joins = derive.joins(found);
    for (a, b) in &joins.pairs {
        if rows.get(a).is_some_and(|x| !x.waiting) && rows.get(b).is_some_and(|x| !x.waiting) {
            uf.join(a, b);
        }
    }
    let mut members: Vec<(String, Vec<Rec>)> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for rid in &order {
        let root = uf.find(rid);
        let i = *at.entry(root.clone()).or_insert_with(|| {
            members.push((root.clone(), Vec::new()));
            members.len() - 1
        });
        members[i].1.push(rows[rid].clone());
    }
    let mut asks: Vec<Map<String, Value>> = Vec::new();
    let mut own_n = 0usize;
    for (_, mut grp) in members {
        // the newest record decides; on one day a closing record wins, then a meeting's own action-list line (AP-1), then one with a
        // due day, then the lowest id
        let pref = |x: &Rec| joins.prefer.contains(x.s("rec_id").unwrap_or(""));
        grp.sort_by_dyn(|a, b| {
            let closed = |x: &Rec| {
                let st = x.s("status").unwrap_or("");
                matches!(st, "done" | "cancelled" | "reassigned") || !is_open(Some(st))
            };
            b.s("observed_at")
                .unwrap_or("")
                .cmp(a.s("observed_at").unwrap_or(""))
                .then(closed(b).cmp(&closed(a)))
                .then(pref(b).cmp(&pref(a)))
                .then(b.due().cmp(&a.due()))
                .then(neg(b.s("rec_id").unwrap_or("")).cmp(&neg(a.s("rec_id").unwrap_or(""))))
        });
        // AP-1: a step done does not finish an assignment whose other steps of the same statement are still open (a branch on the
        // step's outcome is moot once it is done)
        if !is_open(grp[0].s("status"))
            && let Some(k) = grp.iter().position(|x| {
                is_open(x.s("status"))
                    && joins.steps.contains(x.s("rec_id").unwrap_or(""))
                    && x.s("observed_at") == grp[0].s("observed_at")
            })
        {
            let open = grp.remove(k);
            grp.insert(0, open);
        }
        let mut head = grp[0].out.clone();
        let mut head_open = is_open(head.get("status").and_then(Value::as_str));
        // XD-2: a promise stored done with no completion shown is listed open (the stored row keeps its status)
        let mut reopened: Option<Value> = None;
        if !head_open && grp.len() == 1 && head.get("status").and_then(Value::as_str) == Some("done") {
            let ids = [head
                .get("rec_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()];
            if let Some(v) = derive.not_shown_done(&head, &ids) {
                head.insert("stored_status".into(), json!("done"));
                head.insert("status".into(), json!("open"));
                head_open = true;
                reopened = Some(v);
            }
        }
        let mut social = false;
        if head.get("due").and_then(Value::as_str).is_none_or(str::is_empty)
            && let Some(dated) = grp.iter().find(|x| x.due())
            && head_open
        {
            for k in ["due", "due_end", "due_display", "due_confidence"] {
                head.insert(k.into(), dated.out.get(k).cloned().unwrap_or(Value::Null));
            }
        }
        if grp[0].waiting {
            asks.push(waiting_ask(head, &grp, as_of, hidden_copies, derive));
            continue;
        }
        if grp.iter().any(|x| asked_of(&Value::Object(x.out.clone()), is_me)) {
            if grp.iter().any(|x| x.s("role") == Some("addressee")) {
                head.insert("role".into(), json!("addressee"));
            }
        } else {
            // RAS-2 for the reader's own rows: a sentence that only speaks to the reader without a directive form (`you can get that
            // from X`) informs them; it is no action item of theirs whatever owner the extraction gave it
            if grp.iter().all(|x| {
                let q = x.s("quote");
                x.by_reader != Some(true) && crate::addressee::informs_only(q)
            }) {
                continue;
            }
            // AC-5: a hedge, a report of a finished act, narration or a capability is no action item of the reader. AC-9: social talk
            // (`lets chat after this meeting`) is still a promise to meet: it is kept, out of the default view (`lapsed` once its
            // window passed, else `involves` with reason `social`), so it is counted and listable instead of silently dropped
            let why: Vec<Option<&'static str>> = grp
                .iter()
                .map(|x| {
                    let (t, q) = (x.s("text").unwrap_or(""), x.s("quote").unwrap_or(""));
                    // AP-2: a contingency, a description, an opinion, the reader's own question to someone else, a bare-pronoun
                    // acknowledgement
                    crate::closure::not_an_action(t, q).or_else(|| crate::precision::not_an_ask(t, q, is_me))
                })
                .collect();
            social = why.iter().all(|w| *w == Some(crate::basis::SOCIAL));
            if !social && why.iter().all(Option::is_some) {
                continue;
            }
            own_n += usize::from(head_open);
            if !opts.include_own {
                continue;
            }
            head.insert("role".into(), json!("own"));
        }
        if head
            .get("asked_by")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
        {
            let by = grp
                .iter()
                .find_map(|x| x.s("asked_by").filter(|a| !a.is_empty()).map(str::to_string));
            head.insert("asked_by".into(), by.map_or(Value::Null, Value::String));
        }
        let ids: Vec<String> = grp
            .iter()
            .map(|x| x.s("rec_id").unwrap_or("").to_string())
            .collect();
        let mut dv = if head_open {
            derive.derive(&head, &ids)
        } else {
            Derived::default()
        };
        dv.asked_by_other = grp.iter().all(|x| x.by_reader != Some(true))
            && head
                .get("asked_by")
                .and_then(Value::as_str)
                .is_some_and(|a| !a.is_empty());
        // D47: a deadline with a consequence (`confirm within 7 days, after which it is reassigned to ...`) is the ask's due day, and
        // the ask says to whom and when it escalates (and, once a later message reports it, that it was escalated)
        if head_open && let Some(e) = derive.escalation(&head, &ids) {
            if let Some(d) = e.get("due").filter(|d| d.is_string()) {
                dv.due = Some(
                    json!({"due": d, "due_end": null, "due_display": d, "due_confidence": "high", "history": null}),
                );
            }
            for k in ["escalates", "escalated"] {
                if let Some(v) = e.get(k).filter(|v| v.is_object()) {
                    head.insert(k.into(), v.clone());
                }
            }
        }
        if head_open && let Some(d) = &dv.due {
            for k in ["due", "due_end", "due_display", "due_confidence"] {
                head.insert(k.into(), d.get(k).cloned().unwrap_or(Value::Null));
            }
            head.insert(
                "due_history".into(),
                d.get("history").cloned().unwrap_or(Value::Null),
            ); // AC-3
        }
        let gs = |k: &str| head.get(k).and_then(Value::as_str).map(str::to_string);
        let (status, due, due_end, observed) = (
            gs("status").unwrap_or_default(),
            gs("due"),
            gs("due_end"),
            gs("observed_at"),
        );
        let (mut bnd, days) = band_of(&status, due.as_deref(), due_end.as_deref(), as_of);
        if bnd != "done"
            && (is_stale(due.as_deref(), due_end.as_deref(), observed.as_deref(), as_of)
                || grp
                    .iter()
                    .all(|x| x.flags.iter().any(|f| HIDE_FLAGS.contains(&f.as_str())))
                || (bnd == "overdue" && grp.iter().all(|x| x.s("kind") == Some("milestone"))))
        {
            bnd = "stale"; // a checkpoint whose day has passed without a later record is history (SJ-6)
        }
        attach_closure(&mut head, &grp);
        if let Some(v) = reopened {
            head.insert("closure".into(), v);
        }
        // A6b-5: the same ask copied into another document (a channel's day and its thread) whose thread the reader answered: that
        // answer is the ask's
        if head_open
            && head.get("closure").is_none()
            && bnd != "stale"
            && let Some(c) = derive.copy_closure(
                &grp.iter()
                    .filter_map(|x| hidden_copies.get(x.s("rec_id").unwrap_or("")))
                    .flatten()
                    .cloned()
                    .collect::<Vec<_>>(),
            )
        {
            head.insert("closure".into(), c);
        }
        let by_reader = grp.iter().any(|x| x.by_reader == Some(true));
        let own = head.get("role").and_then(Value::as_str) == Some("own");
        if bnd != "done" && bnd != "stale" {
            // the band chain (AK-2): apply_derived first match, then AC-6, A6b-2/6 and AC-9 behind their guards
            bnd = band::run(&mut band::BandCx::new(
                &mut head, dv, bnd, as_of, own, by_reader, social,
            ));
        }
        let doc_flags: BTreeSet<String> = grp
            .iter()
            .filter_map(|x| x.out.get("flags").and_then(Value::as_array))
            .flatten()
            .filter_map(|f| f.as_str().map(str::to_string))
            .collect();
        if !doc_flags.is_empty() {
            head.insert("flags".into(), json!(doc_flags)); // any copy's document flag marks the ask
        }
        let mut copies: Vec<String> = grp[1..]
            .iter()
            .map(|x| x.s("rec_id").unwrap_or("").to_string())
            .collect();
        for x in &grp {
            if let Some(h) = hidden_copies.get(x.s("rec_id").unwrap_or("")) {
                copies.extend(h.iter().cloned());
            }
        }
        copies.sort_dyn();
        copies.dedup();
        head.insert("band".into(), json!(bnd));
        head.insert("days".into(), days.map_or(Value::Null, |d| json!(d)));
        head.insert("copies".into(), json!(copies));
        asks.push(head);
    }
    // AW-1: a request the reader made that their own view lists nowhere (a row of `for_person` the view drops: the reader's own
    // question to someone else)
    if !wait_dups.is_empty() {
        let mut listed_ids: BTreeSet<String> = BTreeSet::new();
        for a in &asks {
            listed_ids.extend(a.get("rec_id").and_then(Value::as_str).map(str::to_string));
            for c in a.get("copies").and_then(Value::as_array).into_iter().flatten() {
                listed_ids.extend(c.as_str().map(str::to_string));
            }
        }
        for w in wait_dups {
            if !listed_ids.contains(w.s("rec_id").unwrap_or("")) {
                let head = w.out.clone();
                asks.push(waiting_ask(
                    head,
                    std::slice::from_ref(&w),
                    as_of,
                    hidden_copies,
                    derive,
                ));
            }
        }
    }
    let band_of_row =
        |x: &Map<String, Value>| x.get("band").and_then(Value::as_str).unwrap_or("").to_string();
    let mut counts = Map::new();
    for b in BANDS {
        counts.insert(
            b.into(),
            json!(asks.iter().filter(|x| band_of_row(x) == b).count()),
        );
    }
    if opts.include_waiting {
        counts.insert(
            WAITING.into(),
            json!(asks.iter().filter(|x| band_of_row(x) == WAITING).count()),
        );
    }
    let listed = |b: &str| band_listed(b, opts);
    let mut shown: Vec<Map<String, Value>> = asks.into_iter().filter(|x| listed(&band_of_row(x))).collect();
    shown.sort_by_cached_key_dyn(sort_key);
    let older_n = shown.iter().filter(|x| older_overdue(x)).count();
    // AC-4: the bands `total` counts (the header's breakdown sums to it; the others are named as not listed)
    let bands = json!(ORDER.iter().filter(|b| listed(b)).collect::<Vec<_>>());
    Listed {
        shown,
        counts,
        bands,
        own_n,
        older_n,
    }
}

/// One page of [`view_all`]'s asks: from `opts.offset`, at most `opts.limit` of them within `opts.budget` bytes.
#[must_use]
pub fn page(view: &Listed, opts: &Opts) -> Map<String, Value> {
    let shown = &view.shown;
    let mut page: Vec<Value> = Vec::new();
    let mut used = 0usize;
    for x in shown.iter().skip(opts.offset) {
        if page.len() >= opts.limit {
            break;
        }
        let mut x: Map<String, Value> = x
            .iter()
            .filter(|(k, _)| *k != "observed_at")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let t = cut(&x["text"], TEXT_CHARS);
        x.insert("text".into(), t);
        let q = cut(&x["quote"], QUOTE_CHARS);
        x.insert("quote".into(), q);
        let copies = x["copies"].as_array().cloned().unwrap_or_default();
        if copies.len() > 20 {
            x.insert("copies_more".into(), json!(copies.len() - 20));
            x.insert("copies".into(), Value::Array(copies[..20].to_vec()));
        }
        let xv = Value::Object(x);
        let n = dumps_default(&xv).len() + 2;
        if !page.is_empty() && used + n > opts.budget {
            break;
        }
        page.push(xv);
        used += n;
    }
    let end = opts.offset + page.len();
    let more = end < shown.len();
    let collapsed: usize = shown
        .iter()
        .map(|x| x["copies"].as_array().map_or(0, Vec::len))
        .sum();
    let mut out = Map::new();
    out.insert("asks".into(), Value::Array(page));
    out.insert("counts".into(), Value::Object(view.counts.clone()));
    if view.older_n > 0 {
        out.insert("overdue_older".into(), json!(view.older_n)); // ORD-1
    }
    out.insert("total".into(), json!(shown.len()));
    out.insert("listed".into(), view.bands.clone());
    out.insert("collapsed".into(), json!(collapsed));
    out.insert("truncated".into(), json!(more));
    out.insert(
        "next_cursor".into(),
        if more {
            json!(format!("o{end}"))
        } else {
            Value::Null
        },
    );
    out.insert("offset".into(), json!(opts.offset));
    out.insert("own".into(), json!(view.own_n));
    out
}

/// AW-1: one request the reader is waiting on (a group of `_waiting` rows, newest first): its own band unless it is finished (its
/// record, or what [`Derive::waiting`] finds), stale (a year past) or hidden as a copy.
fn waiting_ask(
    mut head: Map<String, Value>,
    grp: &[Rec],
    as_of: i64,
    hidden_copies: &BTreeMap<String, Vec<String>>,
    derive: &dyn Derive,
) -> Map<String, Value> {
    let gs = |h: &Map<String, Value>, k: &str| h.get(k).and_then(Value::as_str).map(str::to_string);
    let ids: Vec<String> = grp
        .iter()
        .map(|x| x.s("rec_id").unwrap_or("").to_string())
        .collect();
    let status = gs(&head, "status").unwrap_or_default();
    let (due, due_end, observed) = (gs(&head, "due"), gs(&head, "due_end"), gs(&head, "observed_at"));
    let (mut bnd, days) = band_of(&status, due.as_deref(), due_end.as_deref(), as_of);
    attach_closure(&mut head, grp);
    if bnd != "done" {
        if is_stale(due.as_deref(), due_end.as_deref(), observed.as_deref(), as_of)
            || grp
                .iter()
                .all(|x| x.flags.iter().any(|f| HIDE_FLAGS.contains(&f.as_str())))
        {
            bnd = "stale";
        } else if let Some(c) = derive.waiting(&head, &ids) {
            head.insert("closure".into(), c);
            bnd = "done";
        } else if let Some(end) = due_end.as_deref().or(due.as_deref()).filter(|e| {
            day_number(cslice(e, 0, 10).as_str()).is_some_and(|d| as_of - d > crate::waiting::WAIT_GRACE_DAYS)
        }) {
            // the day it was wanted for is long past: moot or settled outside the store, never done
            let l = band::lapse_object(
                &head,
                crate::basis::WAITING_PAST,
                &cslice(end, 0, 10),
                crate::waiting::WAIT_GRACE_DAYS,
            );
            head.insert("lapsed".into(), l);
            bnd = "lapsed";
        } else {
            bnd = WAITING;
        }
    }
    head.insert("role".into(), json!(WAITING));
    head.insert("asked_by".into(), Value::Null);
    let mut copies: Vec<String> = ids[1..].to_vec();
    for id in &ids {
        if let Some(h) = hidden_copies.get(id) {
            copies.extend(h.iter().cloned());
        }
    }
    copies.sort_dyn();
    copies.dedup();
    head.insert("band".into(), json!(bnd));
    head.insert("days".into(), days.map_or(Value::Null, |d| json!(d)));
    head.insert("copies".into(), json!(copies));
    head
}

/// RAS-1: where the ask was left. A group whose newest record closed it (`done`, `cancelled`, ...) after an open one carries that record
/// as its closure; otherwise the newest record's thread closure (the reader's reply, the records of later messages) is kept as it came.
/// Derived when read; the stored records are never changed.
fn attach_closure(head: &mut Map<String, Value>, grp: &[Rec]) {
    let st = head.get("status").and_then(Value::as_str).unwrap_or("");
    if !is_open(Some(st)) && grp.iter().any(|x| is_open(x.s("status"))) {
        let src = head.get("source").cloned().unwrap_or(Value::Null);
        head.insert(
            "closure".into(),
            json!({"state": st, "date": head.get("observed_at").cloned().unwrap_or(Value::Null),
                   "doc_id": src.get("doc_id").cloned().unwrap_or(Value::Null),
                   "rec_id": head.get("rec_id").cloned().unwrap_or(Value::Null),
                   "text": cut(head.get("text").unwrap_or(&Value::Null), 200)}),
        );
        return;
    }
    if head.get("closure").is_none()
        && let Some(c) = grp.iter().find_map(|x| x.out.get("closure"))
    {
        head.insert("closure".into(), c.clone());
    }
}

/// A6b-1: the thread closure `followed_up` of an information question (`Are they all X?`) whose later records hold another
/// participant's finished statement on the same item (`all 30 are X`): the closure as `done`, basis `answered_by_other`.
fn answered_by_other(
    head: &Map<String, Value>,
    thread: Option<&Value>,
    reader_words: &BTreeSet<String>,
) -> Option<Value> {
    let t = thread.filter(|c| c.get("state").and_then(Value::as_str) == Some("followed_up"))?;
    let text = head.get("text").and_then(Value::as_str).unwrap_or("");
    let quote = head.get("quote").and_then(Value::as_str).unwrap_or("");
    if !crate::settle::info_question(text, quote) {
        return None;
    }
    let skip = |w: &str| reader_words.contains(w);
    let answer = t.get("later").and_then(Value::as_array)?.iter().find(|r| {
        let g = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or("");
        crate::settle::answers_question(quote, g("kind"), g("status"), g("text"), &skip)
    })?;
    let mut done = t.clone();
    if let Some(o) = done.as_object_mut() {
        o.insert("state".into(), json!("done"));
        o.insert("basis".into(), json!(crate::basis::ANSWERED_BY_OTHER));
        o.insert("answer".into(), answer.clone());
        o.insert("derived".into(), json!(true));
    }
    Some(done)
}

/// ORD-1: an `overdue` row due more than [`OLDER_DAYS`] days before `as_of`.
#[must_use]
pub fn older_overdue(x: &Map<String, Value>) -> bool {
    x.get("band").and_then(Value::as_str) == Some("overdue")
        && x.get("days")
            .and_then(Value::as_i64)
            .is_some_and(|d| d < -OLDER_DAYS)
}

/// `_sort_key`: band order, then the most overdue first / the soonest due / the newest record, then `rec_id`. ORD-1: an `overdue` row
/// due more than [`OLDER_DAYS`] ago comes right after the `undated` rows (the band order doubled, the older rows at undated's slot + 1).
fn sort_key(x: &Map<String, Value>) -> (usize, i64, Vec<u32>, String) {
    let band = x.get("band").and_then(Value::as_str).unwrap_or("");
    let pos = |b: &str| ORDER.iter().position(|y| *y == b).unwrap_or(ORDER.len());
    let b = if older_overdue(x) {
        2 * pos("undated") + 1
    } else {
        2 * pos(band)
    };
    let rid = x.get("rec_id").and_then(Value::as_str).unwrap_or("").to_string();
    let days = x.get("days").and_then(Value::as_i64);
    match band {
        "overdue" | "lapsed" => (b, -days.unwrap_or(0), Vec::new(), rid),
        "undated" | "answered" | "involves" | WAITING | "done" | "stale" => (
            b,
            0,
            neg(x.get("observed_at").and_then(Value::as_str).unwrap_or("")),
            rid,
        ),
        _ => (b, days.unwrap_or(0), Vec::new(), rid),
    }
}

/// RAS-1: ` — answered on <date> by <doc>` (or done / followed up), with the first later record, for the text block.
#[must_use]
pub fn closure_text(c: &Value) -> String {
    let Some(state) = c.get("state").and_then(Value::as_str) else {
        return String::new();
    };
    let date = c.get("date").and_then(Value::as_str).unwrap_or("");
    let doc = c.get("doc_id").and_then(Value::as_str).unwrap_or("");
    let verb = match state {
        "answered" => "answered",
        "followed_up" => "followed up",
        "partial" => "partly done (met)",
        s => s,
    };
    let mut t = format!(" \u{2014} {verb} on {date} by {doc}");
    if let Some(b) = c.get("basis").and_then(Value::as_str) {
        use std::fmt::Write as _;
        let _ = write!(t, " [{}]", b.replace('_', " "));
    }
    let first = c
        .get("reply")
        .and_then(Value::as_str)
        .or_else(|| c.get("text").and_then(Value::as_str))
        .or_else(|| {
            c["later"]
                .get(0)
                .and_then(|l| l.get("text"))
                .and_then(Value::as_str)
        });
    if let Some(f) = first.filter(|f| !f.is_empty()) {
        use std::fmt::Write as _;
        let _ = write!(t, ": {}", cslice(f, 0, 140));
    }
    t
}

/// The short text block (CLI and MCP; `my_asks.render`). A cut list always ends with its cursor.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn render(result: &Value) -> String {
    use std::fmt::Write as _;
    let c = &result["counts"];
    let n = |k: &str| c.get(k).and_then(Value::as_i64).unwrap_or(0);
    let off = result.get("offset").and_then(Value::as_i64).unwrap_or(0);
    let asks = result["asks"].as_array().cloned().unwrap_or_default();
    let n_asks = i64::try_from(asks.len()).unwrap_or(i64::MAX);
    let total = result["total"].as_i64().unwrap_or(0);
    let truthy = |v: &Value| tks_core::pyval::truthy(v);
    // AC-4: the breakdown of the header is of the listed bands only, so it sums to the total; a result without `listed` (the
    // reference's) lists the bands it always lists
    let listed: Vec<String> = result.get("listed").and_then(Value::as_array).map_or_else(
        || {
            ORDER
                .iter()
                .filter(|b| listed_by_default(b))
                .map(|b| (*b).to_string())
                .collect()
        },
        |a| a.iter().filter_map(|b| b.as_str().map(str::to_string)).collect(),
    );
    let bands: Vec<String> = ORDER
        .iter()
        .filter(|b| n(b) != 0 && listed.iter().any(|l| l == *b))
        .map(|b| {
            let older = result.get("overdue_older").and_then(Value::as_i64).unwrap_or(0);
            if *b == "overdue" && older > 0 {
                format!("{} overdue ({older} older than {OLDER_DAYS} days)", n(b)) // ORD-1
            } else {
                format!("{} {}", n(b), b.replace('_', " "))
            }
        })
        .collect();
    let mut first = format!(
        "{} ask(s) for {} as of {}: {}",
        total,
        result["person"].as_str().unwrap_or(""),
        result["as_of"].as_str().unwrap_or(""),
        bands.join(", ")
    );
    if truthy(&result["collapsed"]) {
        let _ = write!(first, "; {} duplicate cop(ies) collapsed", result["collapsed"]);
    }
    if truthy(&result["truncated"]) || off != 0 {
        let _ = write!(first, "; showing {}-{}", off + 1, off + n_asks);
    }
    let mut lines = vec![first];
    let mut in_older = false;
    for x in &asks {
        // ORD-1: the older overdue rows sit after the undated ones, under one heading
        let older = x.as_object().is_some_and(older_overdue);
        if older && !in_older {
            lines.push(format!("older than {OLDER_DAYS} days (overdue):"));
        }
        in_older = older;
        let due = [&x["due_display"], &x["due"]]
            .into_iter()
            .find(|v| truthy(v))
            .and_then(Value::as_str)
            .unwrap_or("no due")
            .to_string();
        let band = x["band"].as_str().unwrap_or("");
        let days = x["days"].as_i64();
        let late = match days {
            Some(d) if matches!(band, "overdue" | "stale" | "lapsed" | WAITING) && d < 0 => {
                format!(" ({}d late)", -d)
            }
            _ => String::new(),
        };
        let who = x["asked_by"]
            .as_str()
            .filter(|a| !a.is_empty())
            .map_or(String::new(), |a| format!(" asked by {a}"));
        // D47: when it escalates, and to whom
        let who = format!(
            "{}{who}",
            escalation_tag(x).map_or(String::new(), |t| format!(" [{t}]"))
        );
        let src = &x["source"];
        let date = src
            .get("date")
            .filter(|d| truthy(d))
            .and_then(Value::as_str)
            .unwrap_or("");
        let text = cslice(x["text"].as_str().unwrap_or(""), 0, 140);
        let copies = i64::try_from(x["copies"].as_array().map_or(0, Vec::len)).unwrap_or(0)
            + x.get("copies_more").and_then(Value::as_i64).unwrap_or(0);
        let tail = if x["copies"].as_array().is_some_and(|a| !a.is_empty()) {
            format!(" +{copies} cop(ies)")
        } else {
            String::new()
        };
        let mut extra = String::new();
        if let Some(h) = x.get("due_history").and_then(Value::as_array)
            && h.len() > 1
        {
            let days: Vec<&str> = h
                .iter()
                .filter_map(|e| e.get("due").and_then(Value::as_str))
                .collect();
            let _ = write!(extra, " (due moved: {})", days.join(" -> "));
        }
        if let Some(r) = x
            .get("involves")
            .and_then(|i| i.get("reason"))
            .and_then(Value::as_str)
        {
            let owner = x["involves"]
                .get("owner")
                .and_then(Value::as_str)
                .filter(|o| !o.is_empty())
                .map_or(String::new(), |o| format!(", owner {o}"));
            let _ = write!(extra, " (involves you: {}{owner})", r.replace('_', " "));
        }
        if band == WAITING
            && let Some(o) = x.get("owner").and_then(Value::as_str).filter(|o| !o.is_empty())
        {
            let _ = write!(extra, " (waiting on {o})");
        }
        if let Some(l) = x.get("lapsed").filter(|l| l.is_object()) {
            let end = l["window_end"].as_str().unwrap_or("");
            match l["phrase"].as_str().filter(|p| !p.is_empty()) {
                Some(p) => {
                    let _ = write!(
                        extra,
                        " (lapsed: '{p}' said in {}, window ended {end})",
                        l["source"].as_str().unwrap_or("")
                    );
                }
                // AK-8 (Q1-11): a lapse with no phrase (A6b-2 `fallback_past`, A6b-6 `in_progress`, AW-1 `waiting_past`) names its basis
                None => {
                    let _ = write!(
                        extra,
                        " (lapsed: {}, window ended {end})",
                        l["basis"].as_str().unwrap_or("")
                    );
                }
            }
        }
        lines.push(format!(
            "- [{band}] {due}{late} [{}] {text}{who} ({} {date}){tail}{extra}{}{}",
            x["status"].as_str().unwrap_or(""),
            src["doc_id"].as_str().unwrap_or(""),
            closure_text(&x["closure"]),
            closure_text(&x["progress"])
        ));
    }
    if truthy(&result["truncated"]) {
        lines.push(format!(
            "... {} more: cursor={}",
            total - off - n_asks,
            result["next_cursor"].as_str().unwrap_or("")
        ));
    }
    let mut hidden: Vec<String> = ["lapsed", "involves", "stale", "done"]
        .iter()
        .filter(|b| n(b) != 0 && !listed.iter().any(|l| l == *b))
        .map(|b| format!("{} {b}", n(b)))
        .collect();
    if truthy(&result["own"]) {
        hidden.push(format!("{} own open action(s) (include_own)", result["own"]));
    }
    if !hidden.is_empty() {
        let lapsed_hint = if n("lapsed") != 0 && !listed.iter().any(|l| l == "lapsed") {
            "include_lapsed / "
        } else {
            ""
        };
        lines.push(format!(
            "not listed: {} ({lapsed_hint}include_involved / include_stale / include_done / include_own)",
            hidden.join(", ")
        ));
    }
    lines.join("\n")
}

/// D47: `escalated 2030-04-08 to the skip-level manager` (a later message reported it) or `escalates 2030-04-08 to ...` of an
/// ask row; `None` without an `escalates`.
#[must_use]
pub fn escalation_tag(x: &Value) -> Option<String> {
    let e = x.get("escalates").filter(|e| e.is_object())?;
    let to = e.get("to").and_then(Value::as_str).unwrap_or("");
    let to = if to.is_empty() {
        String::new()
    } else {
        format!(" to {to}")
    };
    Some(match x.get("escalated").filter(|v| v.is_object()) {
        Some(d) => format!(
            "escalated {}{to}",
            d.get("at").and_then(Value::as_str).unwrap_or("")
        ),
        None => format!(
            "escalates {}{to}",
            e.get("at").and_then(Value::as_str).unwrap_or("")
        ),
    })
}

#[cfg(test)]
mod default_view_tests {
    use super::*;

    /// DGC-2: the default view's bands are `band_listed` with every flag off, over every band of `ORDER`; flags on list each band.
    #[test]
    fn listed_by_default_is_band_listed_with_the_flags_off() {
        let opts = |on: bool| Opts {
            include_done: on,
            include_stale: on,
            include_own: true,
            include_involved: on,
            include_lapsed: on,
            include_waiting: on,
            limit: DEFAULT_LIMIT,
            offset: 0,
            budget: 0,
        };
        for b in ORDER {
            assert_eq!(listed_by_default(b), band_listed(b, &opts(false)), "{b}");
            assert!(band_listed(b, &opts(true)), "{b}");
        }
        let listed: Vec<&str> = ORDER.into_iter().filter(|b| listed_by_default(b)).collect();
        assert_eq!(listed, ["overdue", "due_soon", "upcoming", "undated", "answered"]);
    }
}
