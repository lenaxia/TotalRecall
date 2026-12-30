//! Class-level regression tests of the `status_line` precision rules (DECISIONS WP-1..WP-5; wx-precision): a clause that names a
//! second item and a state word but states no dated status of it adds no row, and its near-misses still do.
//! - WP-1 a negated or absent event (`no retry since ..., so no run has shown X cleared`) is not done;
//! - WP-2 an existence or inventory statement (`No hotfix beyond the shipped one`) is no status;
//! - WP-3 a capability or limitation (`can't be X-ed with Y`, `doesn't support`) is no dated status;
//! - WP-4 a hedged clause (`appears to`, `seems`) or a contrastive aside (`X deployed, but that was never the question`) is not done;
//! - WP-5 an earlier event (`historical`, `precedent`, `previously`, `similar issue`, a past month and year) is no status of the day;
//! - WP-6 a state word followed by an adverb (`failed instantly`) is the item's state, not an attribute: the row's status is it.
//!
//! Generated chat, ticket and mail threads with invented names (years 2029-2031), the clause in the first or the second position of
//! its message, and a growth variant (unrelated messages added to the thread).
#![allow(
    clippy::format_push_string,
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::needless_pass_by_value
)] // class tests: a test fails by panicking; generated text

use super::*;
use serde_json::json;

const KINDS: [&str; 3] = ["chat", "ticket", "mail"];
/// (lead item, second item), several identifier shapes
const NAMES: [(&str, &str); 6] = [
    ("QuarrowIngestService", "merge-from-trunk"),
    ("HalvardPortalV3", "east-wave-2-deploy"),
    ("TidewaterDNSCore", "cfg-sync-agent"),
    ("BrindleQueueV2", "nightly-merge-job"),
    ("OsricMetricsHub", "gamma-wave-7"),
    ("PellarAuthBroker", "blue-lane-cutover"),
];

fn thread(kind: &str, msgs: &[(&str, String, String)]) -> String {
    let mut t = match kind {
        "ticket" => {
            "Source: ticket\nSubject: Quarrow importer lag\nDate: 2030-03-04\n\nThe importer lags.\n\n"
                .to_string()
        }
        "mail" => "Subject: RE: Halvard cutover\n\n".to_string(),
        _ => "Source: slack\nSubject: #tidewater-devs: status\nChannel: #tidewater-devs\n\n".to_string(),
    };
    for (author, at, body) in msgs {
        let mut p = author.split(' ');
        let first = p.next().unwrap_or("");
        let last = p.next().unwrap_or("x");
        let hdr = match kind {
            "ticket" => format!("--- {} @ {at}:00Z (correspondence)", first.to_lowercase()),
            "mail" => format!(
                "--- {last}, {first} <{}@example.net> @ {at}:00Z",
                first.to_lowercase()
            ),
            _ => format!(
                "--- {last}, {first} <{}@example.net> @ {at}:00-08:00",
                first.to_lowercase()
            ),
        };
        t.push_str(&format!("{hdr}\n{body}\n\n"));
    }
    t
}

/// The rows the rule adds when `clause` (with `{item}` replaced) is the second clause (`first == false`) or the first clause of a
/// message led by `lead`, `item` named in a later message too, `extra` unrelated messages in between. The lead's own blocker has
/// a record.
fn rows_for(kind: &str, i: usize, clause: &str, first: bool, extra: usize) -> Vec<Value> {
    run_for(kind, i, clause, first, extra).0
}

/// [`rows_for`] with the rule's counters (which exit each clause took).
fn run_for(
    kind: &str,
    i: usize,
    clause: &str,
    first: bool,
    extra: usize,
) -> (Vec<Value>, BTreeMap<&'static str, usize>) {
    let (lead, item) = NAMES[i % NAMES.len()];
    let other = NAMES[(i + 1) % NAMES.len()].1;
    let year = 2029 + i % 3;
    let day = format!("{year}-06-1{}", i % 9);
    let c = clause.replace("{item}", item).replace("{other}", other);
    let body = if first {
        format!("*{lead}* - {c} The build queue is blocked on the lint gate.")
    } else {
        format!("*{lead}* - triage: the build queue is blocked on the lint gate. {c}")
    };
    let mut msgs = vec![
        ("Iris Calloway", format!("{day}T09:0{}", i % 10), body),
        (
            "Iris Calloway",
            format!("{day}T19:30"),
            format!("*{lead}* - {item} is the next job on the board."),
        ),
    ];
    for j in 0..extra {
        msgs.insert(
            1,
            (
                "Pell Dunmore",
                format!("{day}T1{}:{:02}", j % 6, j % 60),
                format!("Lunch order {j} is in; the coffee machine works."),
            ),
        );
    }
    let doc = thread(kind, &msgs);
    let recs = vec![
        json!({"kind": "blocker", "status": "blocked", "text": format!("{lead} is blocked on the lint gate."),
        "quote": "the build queue is blocked on the lint gate", "owner": null, "subject": null, "due": null, "stated_at": day}),
    ];
    let meta = json!({"date": day, "type": "SLACK"});
    let a = analyse_sl(&doc, &meta, &recs);
    let rows = a
        .fixes
        .iter()
        .filter(|f| f["rule"] == "status_line")
        .map(|f| f["record"].clone())
        .collect();
    (rows, a.counts)
}

/// Why the skip variants of a class add no row (WP-T): the counter of their rule, or WP-1's negated event, which works inside
/// `read_states` and counts nothing (the clause has no done reading).
#[derive(Clone, Copy)]
enum Skip {
    Counter(&'static str),
    NegatedEvent,
}

/// The `not_a_status` reasons and the restatement exit: a skip variant takes exactly the one its class names.
const EXITS: [&str; 5] = [
    "status_line_inventory",
    "status_line_capability",
    "status_line_hedged",
    "status_line_earlier",
    "status_line_restated",
];

fn assert_skip_reason(class: &str, why: Skip, clause: &str, c: &str, counts: &BTreeMap<&'static str, usize>) {
    let took: Vec<&str> = EXITS
        .iter()
        .copied()
        .filter(|k| counts.get(k).is_some_and(|n| *n > 0))
        .collect();
    match why {
        Skip::Counter(k) => assert_eq!(took, vec![k], "{class}: {clause}: skipped by {took:?}, not {k}"),
        Skip::NegatedEvent => {
            assert!(
                took.is_empty(),
                "{class}: {clause}: skipped by {took:?}, not the negated event"
            );
            let with = status_states(c);
            let without = status_line::states_without_negated_event(c);
            assert!(!with.contains(&State::Done), "{class}: {clause}: a done reading");
            assert!(
                without.len() > with.len(),
                "{class}: {clause}: no reading for WP-1 to drop ({without:?})"
            );
        }
    }
}

/// Every variant of `skip` adds no row, in every kind, position and growth, and is skipped for the reason `why`; every variant of
/// `keep` adds one row with `status`.
fn check_class(class: &str, why: Skip, skip: &[&str], keep: &[(&str, &str)]) {
    assert!(skip.len() >= 6 && keep.len() >= 3, "{class}: too few variants");
    let mut n = 0;
    for (i, clause) in skip.iter().enumerate() {
        let (_, item) = NAMES[i % NAMES.len()];
        let other = NAMES[(i + 1) % NAMES.len()].1;
        let c = clause.replace("{item}", item).replace("{other}", other);
        for kind in KINDS {
            for first in [false, true] {
                for extra in [0usize, 5, 30] {
                    let (got, counts) = run_for(kind, i, clause, first, extra);
                    assert!(
                        got.is_empty(),
                        "{class} {kind} first={first} x{extra}: {clause}: {got:?}"
                    );
                    assert_skip_reason(class, why, clause, &c, &counts);
                    n += 1;
                }
            }
        }
    }
    for (i, (clause, status)) in keep.iter().enumerate() {
        for kind in KINDS {
            for first in [false, true] {
                let got = rows_for(kind, i + 2, clause, first, 0);
                assert_eq!(
                    got.len(),
                    1,
                    "{class} near-miss {kind} first={first}: {clause}: {got:?}"
                );
                assert_eq!(
                    got[0]["status"], *status,
                    "{class} near-miss {kind}: {clause}: {}",
                    got[0]
                );
                n += 1;
            }
        }
    }
    assert!(n >= 6 * 3 * 2 * 3, "{class}: {n}");
}

#[test]
fn class_wp_negated_event_is_not_done() {
    check_class(
        "WP-1 negated event",
        Skip::NegatedEvent,
        &[
            "No retry since the 04:10Z crash, so no run has shown {item} cleared.",
            "Nobody has re-run {item} since the wipe to show it recovered.",
            "{item}: never re-ran following the disk wipe to confirm it healed.",
            "No rerun of {item} yet to show the step passed.",
            "Not one {item} retry since Tuesday has completed.",
            "There was no fresh run, so nothing shows {item} fixed.",
        ],
        &[
            ("The {item} retry passed.", "done"),
            ("No failures on {item} since the fix.", "done"),
            ("{item} cleared at 14:05 and no alert has come back.", "done"),
            ("{item} is not landing.", "blocked"),
        ],
    );
}

#[test]
fn class_wp_inventory_is_no_status() {
    check_class(
        "WP-2 inventory",
        Skip::Counter("status_line_inventory"),
        &[
            "No hotfix ticket beyond {item} is pending.",
            "Nothing besides {item} has failed today.",
            "No change other than {item} is stuck.",
            "There is nothing except {item} pending.",
            "No other stage than {item} failed.",
            "Nothing else in {item} is blocked.",
        ],
        &[
            ("No failures on {item} since the fix.", "done"),
            ("{item} merged, nothing else changed.", "done"),
            ("{item} shipped; no fix CR is needed.", "done"),
        ],
    );
}

#[test]
fn class_wp_capability_is_no_dated_status() {
    check_class(
        "WP-3 capability",
        Skip::Counter("status_line_capability"),
        &[
            "{item} can't be enabled with the legacy codec bundle.",
            "{item} cannot be re-enabled on legacy hosts.",
            "{item} can not be deployed to the west lanes.",
            "{item} doesn't support the v2 codec and is disabled.",
            "{item} is incompatible with the v2 broker, so it is disabled.",
            "{item} is unable to be merged into the release branch.",
        ],
        &[
            ("{item} can now be enabled.", "done"),
            ("{item} now supports the east lane and is deployed.", "done"),
            ("{item} is enabled on every host.", "done"),
        ],
    );
}

#[test]
fn class_wp_hedged_or_aside_is_not_done() {
    check_class(
        "WP-4 hedged",
        Skip::Counter("status_line_hedged"),
        &[
            "The {item} pushes did appear to have succeeded by noon.",
            "{item} seems healthy from the dashboard.",
            "{item} apparently landed overnight.",
            "{item} looks like it recovered.",
            "I think {item} cleared.",
            "{item} deployed, but that was never the open question.",
        ],
        &[
            ("{item} landed overnight.", "done"),
            ("{item} looks stale.", "blocked"),
            ("{item} landed, but the {other} deploy failed.", "done"),
        ],
    );
}

#[test]
fn class_wp_earlier_event_is_skipped() {
    check_class(
        "WP-5 earlier event",
        Skip::Counter("status_line_earlier"),
        &[
            "Historical note: an outage of {item} (Feb 2029) was fixed by a restart.",
            "{item} previously failed on this step.",
            "In the past {item} recovered by itself.",
            "A similar incident on {item} was fixed by a restart.",
            "{item} failed with a timeout error last year.",
            "{item} landed in March during the freeze.",
        ],
        &[
            ("{item} landed at 14:05.", "done"),
            ("{item} failed about 3h ago.", "blocked"),
            ("{item} fixed (Jun 2031).", "done"),
            ("{item} landed in June.", "done"),
        ],
    );
}

/// A skipped clause is no statement of the channel either (WX-4): a hedged `seems healthy` in an earlier document of the channel
/// does not make a later plain `healthy` a restatement; a plain one does.
#[test]
fn class_wp_skipped_clause_is_no_prior_statement() {
    for (i, (lead, item)) in NAMES.iter().enumerate() {
        let year = 2029 + i % 3;
        let earlier = |clause: &str| {
            let doc = thread(
                "chat",
                &[(
                    "Iris Calloway",
                    format!("{year}-03-0{}T08:00", 1 + i % 8),
                    format!(
                        "*{lead}* - the queue is blocked. {}",
                        clause.replace("{item}", item)
                    ),
                )],
            );
            status_statements_of(&doc, &json!({"date": format!("{year}-03-01")}))
        };
        assert!(earlier("{item} seems healthy.").is_empty(), "{lead}");
        assert!(earlier("{item} previously failed.").is_empty(), "{lead}");
        assert_eq!(earlier("{item} healthy.").len(), 1, "{lead}");
    }
}

/// WP-6: an adverb after a state word keeps it the item's state (`{item} failed instantly while the {other} step passed` is the
/// item's failure, not the other step's pass); a state word before a noun stays an attribute (`the failed sends of {item}`).
#[test]
fn class_wp_state_word_before_an_adverb_is_the_items_state() {
    let cases = [
        (
            "the {item} bake step failed instantly while the {other} checks passed.",
            "blocked",
        ),
        (
            "{item} failed silently at the cutover and the {other} lane passed.",
            "blocked",
        ),
        ("{item} landed quietly while the {other} run stalled.", "done"),
        ("{item} deployed automatically; nothing else moved.", "done"),
        (
            "{item} rolled back immediately while {other} succeeded.",
            "blocked",
        ),
        ("{item} cleared overnight while {other} turned red.", "done"),
        ("{item} landed early and the {other} run stalled.", "done"),
    ];
    let mut n = 0;
    for (i, (clause, status)) in cases.iter().enumerate() {
        for kind in KINDS {
            for first in [false, true] {
                let got = rows_for(kind, i, clause, first, 0);
                assert_eq!(got.len(), 1, "{kind} first={first}: {clause}: {got:?}");
                assert_eq!(got[0]["status"], *status, "{kind}: {clause}: {}", got[0]);
                n += 1;
            }
        }
    }
    assert_eq!(n, 42);
    // near-misses: a state word before a noun is an attribute: no row
    for (i, clause) in [
        "the failed sends of {item} are retried hourly.",
        "the stale rows of {item} are kept.",
        "a stuck queue of {item} jobs.",
        // SL-F (b): a frequency adjective in `-ly` is no adverb
        "the failed nightly run of {item} is retried.",
        "a stale daily report of {item} is mailed.",
        "the stuck weekly sync of {item} is skipped.",
    ]
    .iter()
    .enumerate()
    {
        for kind in KINDS {
            assert!(rows_for(kind, i, clause, false, 0).is_empty(), "{kind}: {clause}");
        }
    }
}

/// SL-W (a): `may` is the modal only when no day or year follows it, no preposition or time word comes before it, and it is not
/// written `May` inside the clause: a clause dated in May is a status (the message days are in June), a modal `may` a hedge.
#[test]
fn class_slw_may_month_is_a_date_not_a_hedge() {
    check_class(
        "SL-W may",
        Skip::Counter("status_line_restated"),
        &[
            "{item} may have landed overnight.",
            "{item} may be blocked by the {other} lane.",
            "May {item} be re-enabled now?",
            "{item} may not be deployed yet.",
            "The {item} rollout may well have failed.",
            "{item} may be fixed by now.",
        ],
        &[
            ("{item} landed on May 3.", "done"),
            ("On May 2 {item} failed.", "blocked"),
            ("{item} cleared on May 13 at 14:05.", "done"),
            ("{item} has been healthy since May 4.", "done"),
        ],
    );
}

/// SL-W (c): `back in` is an earlier period only before a month or a year (`back in March`, `back in 2027`); `back in service`,
/// `back in prod`, `rolled back in the east lane` state the item's state now.
#[test]
fn class_slw_back_in_is_earlier_only_before_a_period() {
    check_class(
        "SL-W back in",
        Skip::Counter("status_line_earlier"),
        &[
            "{item} failed on a full disk back in 2027.",
            "{item} landed on trunk back in March.",
            "{item} was disabled for good back in December.",
            "Back in January {item} recovered by itself.",
            "{item} was rolled back in Nov 2028.",
            "{item} passed on every host back in 2028.",
        ],
        &[
            ("{item} recovered and is back in service.", "done"),
            ("{item} is back in prod and healthy.", "done"),
            ("{item} back in rotation, alarms cleared.", "done"),
            ("{item} was rolled back in the east lane.", "blocked"),
        ],
    );
}

/// SL-L (debt-pass6 Q1): one wording for each WP alternative family with 20 DEV documents or more that no other test words, and
/// for `can finally` (WP-3's change cue, entered with one DEV document). Each in every kind, both positions and with growth: a skip
/// takes its rule's exit, a keep adds one row of its status.
#[test]
fn class_wp_alternative_families_have_a_wording() {
    enum Want {
        Skip(Skip),
        Keep(&'static str),
    }
    use Want::{Keep, Skip as S};
    let hedged = Skip::Counter("status_line_hedged");
    let earlier = Skip::Counter("status_line_earlier");
    let cases: [(&str, Want); 12] = [
        ("{item} can finally be enabled.", Keep("done")),
        ("{item} appeared to have recovered by noon.", S(hedged)),
        ("{item} maybe landed overnight.", S(hedged)),
        ("Not sure {item} cleared.", S(hedged)),
        ("{item} landed, though the timing is unclear.", S(hedged)),
        ("Similar tickets on {item} were fixed by a restart.", S(earlier)),
        ("{item} failed on this step three weeks ago.", S(earlier)),
        ("Two months ago {item} landed on trunk.", S(earlier)),
        ("No alarms fired, and {item} recovered.", Keep("done")),
        ("No errors in the log, and {item} landed.", Keep("done")),
        ("No new errors on {item} since the fix.", Keep("done")),
        ("Neither retry of {item} completed.", S(Skip::NegatedEvent)),
    ];
    let mut n = 0;
    for (i, (clause, want)) in cases.iter().enumerate() {
        let (_, item) = NAMES[i % NAMES.len()];
        let other = NAMES[(i + 1) % NAMES.len()].1;
        let c = clause.replace("{item}", item).replace("{other}", other);
        for kind in KINDS {
            for first in [false, true] {
                for extra in [0usize, 5, 30] {
                    let (got, counts) = run_for(kind, i, clause, first, extra);
                    match want {
                        S(why) => {
                            assert!(got.is_empty(), "{kind} first={first} x{extra}: {clause}: {got:?}");
                            assert_skip_reason("SL-L", *why, clause, &c, &counts);
                        }
                        Keep(status) => {
                            assert_eq!(got.len(), 1, "{kind} first={first} x{extra}: {clause}: {got:?}");
                            assert_eq!(got[0]["status"], *status, "{kind}: {clause}: {}", got[0]);
                        }
                    }
                    n += 1;
                }
            }
        }
    }
    assert_eq!(n, 12 * 3 * 2 * 3);
}
