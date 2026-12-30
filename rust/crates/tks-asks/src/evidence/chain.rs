//! The derive chain of [`StoreDerive`] as a table (asks-consol AK-1, AK-9; debt-pass3 Q1-1 / Q1-7 / Q1-14 / Q1-19). Each step is
//! `(decision id, gate, rule)`; a step runs only while its [`Gate`] is open, and its rule writes its slot of [`Derived`]. The gates
//! copy the inline `if`s of 2b72173 exactly: XD-1, AC-8b and AC-1d need no `done` and no `answered`; CP-1 needs no `done` only, so an
//! AC-8 `answered` alternative ask can still be settled (DECISIONS CP-1, S012).

#![allow(clippy::semicolon_if_nothing_returned)] // a step's rule is one assignment to its slot

use std::cell::OnceCell;
use std::collections::BTreeSet;

use serde_json::{Map, Value};

use super::StoreDerive;
use crate::closure::Ev;
use crate::my_asks::Derived;

/// What one ask's rules read, computed at most once per ask (Q1-7, Q1-19): `item_of(text)` and AC-8's `followups`.
pub(super) struct AskCtx<'h> {
    pub(super) ev: Ev,
    /// the listed head (none for CP-1's main ask)
    pub(super) head: Option<&'h Map<String, Value>>,
    pub(super) ids: &'h [String],
    /// the group's record ids: a record of the group never closes or moves its own ask
    pub(super) group: BTreeSet<String>,
    item: OnceCell<(BTreeSet<String>, BTreeSet<String>)>,
    followups: OnceCell<Vec<Value>>,
}

impl<'h> AskCtx<'h> {
    pub(super) fn new(ev: Ev, head: Option<&'h Map<String, Value>>, ids: &'h [String]) -> Self {
        let mut group: BTreeSet<String> = ids.iter().cloned().collect();
        if head.is_none() {
            group.insert(ev.rec_id.clone()); // a record read on its own is a group of itself
        }
        Self {
            ev,
            head,
            ids,
            group,
            item: OnceCell::new(),
            followups: OnceCell::new(),
        }
    }

    pub(super) fn item(&self, d: &StoreDerive) -> &(BTreeSet<String>, BTreeSet<String>) {
        self.item.get_or_init(|| d.item_of(&self.ev.text))
    }

    pub(super) fn followups(&self, d: &StoreDerive) -> &[Value] {
        self.followups
            .get_or_init(|| d.followups_inner(self).unwrap_or_default())
    }
}

/// When a step runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Gate {
    Always,
    NoDone,
    NoDoneNoAnswered,
}

/// `(decision id, gate, rule)`; the rule writes its own slot.
pub(super) type Step = (
    &'static str,
    Gate,
    fn(&StoreDerive<'_, '_>, &AskCtx<'_>, &mut Derived),
);

const DONE: Step = ("AC-1", Gate::NoDone, |d, cx, o| o.done = d.done(cx));
const CLOSED_LATER: Step = ("AP-3", Gate::NoDone, |d, cx, o| o.done = d.closed_later(cx));
const SAID_DONE: Step = ("AR-3", Gate::NoDone, |d, cx, o| o.done = d.said_done(&cx.ev));
const CROSS_DOC: Step = ("XD-1", Gate::NoDoneNoAnswered, |d, cx, o| {
    o.done = d.cross_doc(&cx.ev)
});

/// The chain after D-1..D-3 (an ask that is not the reader's own reads nothing else), in order.
pub(super) const DERIVE_CHAIN: &[Step] = &[
    ("AC-3", Gate::Always, |d, cx, o| o.due = d.due(cx)),
    DONE,
    CLOSED_LATER,
    SAID_DONE,
    ("XC-3", Gate::NoDone, |d, cx, o| o.done = d.released(cx)),
    ("A9F-1", Gate::NoDone, |d, cx, o| {
        o.done = d.appointment_settled(&cx.ev)
    }),
    ("A9F-2", Gate::NoDone, |d, cx, o| o.done = d.told_time(&cx.ev)),
    ("AC-8", Gate::NoDone, |d, cx, o| o.answered = d.followup(cx)),
    CROSS_DOC,
    ("CP-1", Gate::NoDone, |d, cx, o| {
        o.done = d.alternative_settled(&cx.ev)
    }),
    ("AC-6", Gate::Always, |d, cx, o| {
        o.lapse = d.lapse(cx, o.due.as_ref())
    }),
    ("AC-8b", Gate::NoDoneNoAnswered, |d, cx, o| {
        let end = o
            .lapse
            .as_ref()
            .and_then(|l| l.get("window_end"))
            .and_then(Value::as_str)
            .map(str::to_string);
        o.answered = end.and_then(|e| d.meeting_held(cx, &e));
    }),
    ("AC-1d", Gate::NoDoneNoAnswered, |d, cx, o| {
        o.partial = d.partial(&cx.ev)
    }),
];

/// CP-1's test that an alternative ask's main ask is finished (besides its stored `done`), first match: the subset of the main ask's
/// own chain DECISIONS CP-1 names, without the A9F closers, AC-8 and the band chain's thread rules (Q1-14: aligning waits for a
/// measurement).
pub(super) const MAIN_ASK_CLOSERS: &[Step] = &[DONE, CLOSED_LATER, SAID_DONE, CROSS_DOC];

/// Run `table` over an ask from `out`; the first-match tables start from an empty [`Derived`] and read `done`.
pub(super) fn run(d: &StoreDerive, cx: &AskCtx, table: &[Step], out: &mut Derived) {
    for (_, gate, rule) in table {
        let open = match gate {
            Gate::Always => true,
            Gate::NoDone => out.done.is_none(),
            Gate::NoDoneNoAnswered => out.done.is_none() && out.answered.is_none(),
        };
        if open {
            rule(d, cx, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DERIVE_CHAIN, Gate, MAIN_ASK_CLOSERS};

    /// The order and gates are the behaviour: pinned besides the provenance snapshot.
    #[test]
    fn derive_chain_order_and_gates_are_pinned() {
        use Gate::{Always as A, NoDone as N, NoDoneNoAnswered as NN};
        let got: Vec<(&str, Gate)> = DERIVE_CHAIN.iter().map(|s| (s.0, s.1)).collect();
        let want = [
            ("AC-3", A),
            ("AC-1", N),
            ("AP-3", N),
            ("AR-3", N),
            ("XC-3", N),
            ("A9F-1", N),
            ("A9F-2", N),
            ("AC-8", N),
            ("XD-1", NN),
            ("CP-1", N),
            ("AC-6", A),
            ("AC-8b", NN),
            ("AC-1d", NN),
        ];
        assert_eq!(got, want);
        let main: Vec<&str> = MAIN_ASK_CLOSERS.iter().map(|s| s.0).collect();
        assert_eq!(main, ["AC-1", "AP-3", "AR-3", "XD-1"]);
    }
}
