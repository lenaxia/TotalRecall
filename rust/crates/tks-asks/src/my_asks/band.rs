//! The band chain of an open listed ask as data (asks-consol AK-2, debt-pass3 Q1-1): what [`super::view_all`] does with a group's
//! [`Derived`] once its date band is known (not `done`, not `stale`), in order. Behaviour-neutral: every rule, its order, its guard
//! and every key it writes (in the order it writes it; the maps keep insertion order) are the ones `apply_derived` and the post rules
//! had written inline (`my_asks.rs` at 2b72173), pinned by the provenance snapshot (`class_asks_provenance_snapshot`).
//!
//! The first part (gate [`BandGate::Unsettled`]) is first-match: the first rule that names a band ends it, and a rule that names none
//! (the AC-2 flag, AC-1d's progress) lets the next one run. The post rules then run in order, each behind its own guard on the band
//! reached so far, so a lapse (AC-6, A6b-2/6) keeps AC-9 from moving the ask to `involves`.

use serde_json::{Map, Value, json};

use crate::basis;
use crate::my_asks::Derived;

/// What the band chain reads and writes for one group.
pub(super) struct BandCx<'a> {
    pub(super) head: &'a mut Map<String, Value>,
    pub(super) dv: Derived,
    /// the head's closure before the chain (the RAS-1 thread, a copy's, XD-2's); set by [`BandCx::new`] (G-3, debt4-fix)
    thread: Option<Value>,
    pub(super) bnd: &'static str,
    pub(super) as_of: i64,
    /// RAS-3: the reader's own row (`role` `own`)
    pub(super) own: bool,
    /// a record of the group is a message the reader wrote
    pub(super) by_reader: bool,
    /// AC-9: every record of the group is social talk (decided at the AC-5 test)
    pub(super) social: bool,
}

impl<'a> BandCx<'a> {
    /// The context of one group; `thread` is the head's closure as the chain finds it.
    pub(super) fn new(
        head: &'a mut Map<String, Value>,
        dv: Derived,
        bnd: &'static str,
        as_of: i64,
        own: bool,
        by_reader: bool,
        social: bool,
    ) -> Self {
        let thread = head.get("closure").cloned();
        BandCx {
            head,
            dv,
            thread,
            bnd,
            as_of,
            own,
            by_reader,
            social,
        }
    }
}

/// When a step of [`BAND_CHAIN`] runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BandGate {
    /// while no earlier step of the first-match part named a band (`apply_derived`)
    Unsettled,
    /// AC-6: the band reached is one of these
    Bands(&'static [&'static str]),
    /// A6b-2 / A6b-6: the reader's own row, said by the reader (the rule reads the band itself)
    OwnByReader,
    /// AC-9: social talk not already lapsed or involves
    Social,
}

/// `(decision id, gate, rule)`; a rule names the band it moves the ask to, if any.
pub(super) type BandStep = (
    &'static str,
    BandGate,
    fn(&mut BandCx<'_>) -> Option<&'static str>,
);

/// The band chain, in order.
pub(super) const BAND_CHAIN: &[BandStep] = &[
    ("AC-2 conditional", BandGate::Unsettled, conditional),
    ("AC-2 involves", BandGate::Unsettled, involves),
    ("AC-1 done", BandGate::Unsettled, done),
    (
        "RAS-1 thread answered (AC-1c, A6-4)",
        BandGate::Unsettled,
        thread_answered,
    ),
    ("AC-8 answered", BandGate::Unsettled, answered),
    ("A6b-1 answered by other", BandGate::Unsettled, answered_by_other),
    ("AC-1d partial", BandGate::Unsettled, partial),
    ("AC-6 lapse", BandGate::Bands(&["overdue", "undated"]), lapse),
    ("A6b-2 / A6b-6 moot", BandGate::OwnByReader, moot),
    (
        "APP-1 appointment past",
        BandGate::Bands(&["overdue", "undated"]),
        appointment_past,
    ),
    ("SR-1 status report", BandGate::OwnByReader, status_report),
    ("AC-9 social", BandGate::Social, social),
];

/// Run [`BAND_CHAIN`]; the band the ask ends in.
pub(super) fn run(cx: &mut BandCx<'_>) -> &'static str {
    let mut settled = false;
    for (_, gate, rule) in BAND_CHAIN {
        let open = match *gate {
            BandGate::Unsettled => !settled,
            BandGate::Bands(b) => b.contains(&cx.bnd),
            BandGate::OwnByReader => cx.own && cx.by_reader,
            BandGate::Social => cx.social && !matches!(cx.bnd, "lapsed" | "involves"),
        };
        if !open {
            continue;
        }
        if let Some(b) = rule(cx) {
            cx.bnd = b;
            settled |= *gate == BandGate::Unsettled;
        }
    }
    cx.bnd
}

/// A lapse object of a rule that has no phrase (A6b-2, A6b-6, the waiting path's `waiting_past`): `basis`, the day it ended, the
/// grace period, the ask's document and record.
pub(super) fn lapse_object(head: &Map<String, Value>, basis: &str, end: &str, grace_days: i64) -> Value {
    json!({"basis": basis, "window_end": end, "grace_days": grace_days,
           "doc_id": head["source"]["doc_id"].clone(), "rec_id": head.get("rec_id").cloned().unwrap_or(Value::Null),
           "derived": true})
}

/// A thread closure turned into `done` by `basis` (AC-1c, A6-4).
fn thread_done(t: &Value, basis: &str) -> Value {
    let mut done = t.clone();
    if let Some(o) = done.as_object_mut() {
        o.insert("state".into(), json!("done"));
        o.insert("basis".into(), json!(basis));
        o.insert("derived".into(), json!(true));
    }
    done
}

/// debt9-fix TG-2: a closure the asker's later "still open" voids: the thread closure says the asker wrote it after the reader's
/// reply (`asker_says_open`), and the closure is of that thread's document, dated on or before that reply.
fn voided_by_asker(thread: &Value, done: &Value) -> bool {
    let doc = |v: &Value| {
        v.get("doc_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim_end_matches(".md")
            .to_string()
    };
    let date = |v: &Value| v.get("date").and_then(Value::as_str).unwrap_or("").to_string();
    thread.get("asker_says_open").and_then(Value::as_bool) == Some(true)
        && !doc(done).is_empty()
        && doc(done) == doc(thread)
        && !date(done).is_empty()
        && date(done) <= date(thread)
}

/// AC-2: the owner takes it only if nobody else does (a flag; no band).
fn conditional(cx: &mut BandCx<'_>) -> Option<&'static str> {
    if cx.dv.conditional {
        cx.head.insert("conditional".into(), json!(true));
    }
    None
}

/// AC-2 / AC-7 / AP-2: not the reader's own.
fn involves(cx: &mut BandCx<'_>) -> Option<&'static str> {
    let inv = cx.dv.involves.take()?;
    cx.head.insert("involves".into(), inv);
    Some("involves")
}

/// A later record or word shows it done (the derive chain's `done`, or AC-8's `answered` whose state is `done`); the thread closure
/// is kept as `closure.thread`.
fn done(cx: &mut BandCx<'_>) -> Option<&'static str> {
    let mut done = cx.dv.done.take().or_else(|| {
        cx.dv
            .answered
            .as_ref()
            .filter(|a| a.get("state").and_then(Value::as_str) == Some("done"))
            .cloned()
    })?;
    // debt9-fix TG-2: the asker's later "still open" in the ask's thread (TG-1's `asker_says_open`) voids every closer of that
    // thread said on or before the reader's reply, not only the reply's own words: a done record or word of that document
    if cx.thread.as_ref().is_some_and(|t| voided_by_asker(t, &done)) {
        return None;
    }
    if let (Some(t), Some(o)) = (cx.thread.clone(), done.as_object_mut()) {
        o.insert("thread".into(), t);
    }
    cx.head.insert("closure".into(), done);
    Some("done")
}

/// RAS-1: the reader answered in the ask's thread. AC-1c: the answer itself reports the work finished (`This has been completed.`):
/// done, by that answer. A6-4: an ask for information that the reader's reply answers in a chat (`Yes, X has acked capacity`, `11/30 is
/// our high confidence date`; an ask for a date needs a date in the answer): the answer was the deliverable. A ticket or a mail thread
/// follows its ask to its own close. Else `answered`.
fn thread_answered(cx: &mut BandCx<'_>) -> Option<&'static str> {
    let t = cx
        .thread
        .as_ref()
        .filter(|c| c.get("state").and_then(Value::as_str) == Some("answered"))?
        .clone();
    let ask_words = format!(
        "{} {}",
        cx.head.get("text").and_then(Value::as_str).unwrap_or(""),
        cx.head.get("quote").and_then(Value::as_str).unwrap_or("")
    );
    // a10-resid TG-1: the asker said it is still open after this reply, so the reply's `done` closes nothing
    let asker_open = t.get("asker_says_open").and_then(Value::as_bool) == Some(true);
    if !asker_open
        && t.get("reply")
            .and_then(Value::as_str)
            .is_some_and(|r| crate::closure::says_completed(r) && crate::closure::answer_about(r, &ask_words))
    {
        cx.head
            .insert("closure".into(), thread_done(&t, basis::ANSWER_SAYS_DONE));
        return Some("done");
    }
    if !asker_open
        && cx.dv.chat
        && crate::closure::asks_information(&ask_words)
        && t.get("reply").and_then(Value::as_str).is_some_and(|r| {
            crate::closure::gives_answer(r)
                && (!crate::closure::asks_date(&ask_words) || crate::closure::names_time(r))
        })
    {
        cx.head
            .insert("closure".into(), thread_done(&t, basis::ANSWERED_QUESTION));
        return Some("done");
    }
    Some("answered")
}

/// AC-8: the reader's later message in the same conversation, or the meeting held (AC-8b); the thread closure is kept as
/// `closure.thread`.
fn answered(cx: &mut BandCx<'_>) -> Option<&'static str> {
    let mut a = cx.dv.answered.take()?;
    if let Some(t) = cx.thread.clone()
        && let Some(o) = a.as_object_mut()
    {
        o.insert("thread".into(), t);
    }
    cx.head.insert("closure".into(), a);
    Some("answered")
}

/// A6b-1: an information question to the reader in a chat that another participant answered in its thread.
fn answered_by_other(cx: &mut BandCx<'_>) -> Option<&'static str> {
    if !(cx.dv.chat && cx.dv.asked_by_other) {
        return None;
    }
    let done = super::answered_by_other(cx.head, cx.thread.as_ref(), &cx.dv.reader_words)?;
    cx.head.insert("closure".into(), done);
    Some("done")
}

/// AC-1d: later meetings with the people it names mark it `partial` in its own band (`progress` when a thread closure is kept).
fn partial(cx: &mut BandCx<'_>) -> Option<&'static str> {
    if let Some(p) = cx.dv.partial.take() {
        if let Some(t) = cx.thread.clone() {
            cx.head.insert("progress".into(), p);
            cx.head.insert("closure".into(), t);
        } else {
            cx.head.insert("closure".into(), p);
        }
    }
    None
}

/// AC-6: a short-horizon chat or meeting promise past its window and the grace period; never deleted, never done.
fn lapse(cx: &mut BandCx<'_>) -> Option<&'static str> {
    let l = cx.dv.lapse.clone()?;
    if !l
        .get("window_end")
        .and_then(Value::as_str)
        .is_some_and(|e| crate::chat::lapsed(e, cx.as_of))
    {
        return None;
    }
    cx.head.insert("lapsed".into(), l);
    Some("lapsed")
}

/// APP-1 (stale-asks, C3-3 (a)): an ask to attend an appointment ([`crate::appointment::is_appointment`]) whose day (`due_end`, else
/// `due`) ended more than AC-6's grace before `as_of` lapses, basis `appointment_past`: the meeting was held or missed, nothing is
/// owed. Behind AC-6 and A6b-2 / A6b-6 (a short-horizon, fallback or in-progress lapse keeps its own basis) and only from `overdue` / `undated` (an `answered` ask, e.g. AC-8b's
/// meeting held, keeps the rule that settled it). No day, or a day within the grace or ahead: nothing changes.
fn appointment_past(cx: &mut BandCx<'_>) -> Option<&'static str> {
    let head = &*cx.head;
    let s = |k: &str| head.get(k).and_then(Value::as_str).unwrap_or("");
    let end = [s("due_end"), s("due")]
        .into_iter()
        .find(|d| !d.is_empty())
        .map(|d| crate::py::cslice(d, 0, 10))?;
    if !crate::chat::lapsed(&end, cx.as_of) || !crate::appointment::is_appointment(s("text"), s("quote")) {
        return None;
    }
    let l = lapse_object(head, basis::APPOINTMENT_PAST, &end, crate::chat::LAPSE_GRACE_DAYS);
    cx.head.insert("lapsed".into(), l);
    Some("lapsed")
}

/// A6b-2: the reader's offer to stand in when others are absent, for a day that has passed: moot, never done. A6b-6: an act the
/// reader reported in progress in a chat (`I'm pushing back on them`, `I'm on the call and will be responding`), undated: its window
/// is the day it was said.
fn moot(cx: &mut BandCx<'_>) -> Option<&'static str> {
    let head = &*cx.head;
    let q = head.get("quote").and_then(Value::as_str).unwrap_or("");
    let day = |k: &str| {
        head.get(k)
            .and_then(Value::as_str)
            .filter(|x| !x.is_empty())
            .map(|x| crate::py::cslice(x, 0, 10))
    };
    let (basis, end) = if cx.bnd == "overdue" && crate::settle::fallback_offer(q) {
        day("due_end")
            .or_else(|| day("due"))
            .map(|e| (basis::FALLBACK_PAST, e))
    } else if cx.bnd == "undated" && cx.dv.chat && crate::settle::in_progress(q) {
        day("observed_at").map(|e| (basis::IN_PROGRESS, e))
    } else {
        None
    }?;
    if !crate::chat::lapsed(&end, cx.as_of) {
        return None;
    }
    let l = lapse_object(cx.head, basis, &end, crate::chat::LAPSE_GRACE_DAYS);
    cx.head.insert("lapsed".into(), l);
    Some("lapsed")
}

/// status-asks SR-1: the reader's own row, said by the reader, still listed and without a due, whose source sentence is a status
/// report that promises nothing ([`crate::status::status_report`]) is listed with the asks that only involve the reader (reason
/// `status_report`). Behind the lapses (a lapsed row keeps its basis) and APP-1; a due or a future act keeps the ask.
fn status_report(cx: &mut BandCx<'_>) -> Option<&'static str> {
    if !matches!(cx.bnd, "overdue" | "due_soon" | "undated" | "answered") {
        return None;
    }
    let head = &*cx.head;
    let has = |k: &str| head.get(k).and_then(Value::as_str).is_some_and(|x| !x.is_empty());
    if has("due") || has("due_end") {
        return None;
    }
    crate::status::status_report(head.get("quote").and_then(Value::as_str).unwrap_or(""))?;
    let v = json!({"reason": basis::STATUS_REPORT, "owner": Value::Null, "doc_id": cx.head["source"]["doc_id"].clone(),
                   "rec_id": cx.head.get("rec_id").cloned().unwrap_or(Value::Null)});
    cx.head.insert("involves".into(), v);
    Some("involves")
}

/// AC-9: social talk whose window has not passed (or has none), or that the reader already answered, is listed with the asks that
/// only involve the reader: never in the default view. D3F-10 (Q1-10): the document is the head's `source.doc_id`.
#[allow(clippy::unnecessary_wraps)] // a rule of the table: every rule names a band or none
fn social(cx: &mut BandCx<'_>) -> Option<&'static str> {
    let v = json!({"reason": basis::SOCIAL, "owner": Value::Null, "doc_id": cx.head["source"]["doc_id"].clone(),
                   "rec_id": cx.head.get("rec_id").cloned().unwrap_or(Value::Null)});
    cx.head.insert("involves".into(), v);
    Some("involves")
}

#[cfg(test)]
mod tests {
    use super::{BAND_CHAIN, BandGate};

    /// The order and gates of the band chain are the behaviour: pinned here besides the provenance snapshot.
    #[test]
    fn band_chain_order_and_gates_are_pinned() {
        let got: Vec<(&str, BandGate)> = BAND_CHAIN.iter().map(|s| (s.0, s.1)).collect();
        let first = BandGate::Unsettled;
        let want = vec![
            ("AC-2 conditional", first),
            ("AC-2 involves", first),
            ("AC-1 done", first),
            ("RAS-1 thread answered (AC-1c, A6-4)", first),
            ("AC-8 answered", first),
            ("A6b-1 answered by other", first),
            ("AC-1d partial", first),
            ("AC-6 lapse", BandGate::Bands(&["overdue", "undated"])),
            ("A6b-2 / A6b-6 moot", BandGate::OwnByReader),
            ("APP-1 appointment past", BandGate::Bands(&["overdue", "undated"])),
            ("SR-1 status report", BandGate::OwnByReader),
            ("AC-9 social", BandGate::Social),
        ];
        assert_eq!(got, want);
    }
}
