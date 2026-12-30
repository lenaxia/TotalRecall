//! Class-level regression tests of the `status_line` rule (DECISIONS WX-2; blind audit #9 W9-18 / W9-19 class: an earlier dated
//! status of an item, or a status of a second item of a message, has no row when the extraction keeps one record per item).
//! Generated chat, ticket and mail threads with invented names (years 2029-2031), the state in every message position, several
//! state words and clause separators, near-misses that must add nothing, the per-document bound, and a growth variant (unrelated
//! messages added to the same thread).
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

/// A thread of `kind` "chat" (`--- Last, First <addr> @ <ISO time with offset>`), "ticket" (`--- login @ <ISO>Z (correspondence)`)
/// or "mail" (`--- Last, First <addr> @ <ISO>Z`). `msgs` = (author, ISO local time `YYYY-MM-DDTHH:MM`, body).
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
        let hdr = match kind {
            "ticket" => format!("--- {author} @ {at}:00Z (correspondence)"),
            "mail" => {
                let mut p = author.split(' ');
                let first = p.next().unwrap_or("");
                let last = p.next().unwrap_or("x");
                format!(
                    "--- {last}, {first} <{}@example.net> @ {at}:00Z",
                    first.to_lowercase()
                )
            }
            _ => {
                let mut p = author.split(' ');
                let first = p.next().unwrap_or("");
                let last = p.next().unwrap_or("x");
                format!(
                    "--- {last}, {first} <{}@example.net> @ {at}:00-08:00",
                    first.to_lowercase()
                )
            }
        };
        t.push_str(&format!("{hdr}\n{body}\n\n"));
    }
    t
}

fn meta(date: &str) -> Value {
    json!({"date": date, "type": "SLACK"})
}

fn rec(kind: &str, status: &str, text: &str, quote: &str, day: &str) -> Value {
    json!({"kind": kind, "status": status, "text": text, "quote": quote, "owner": null, "subject": null, "due": null,
           "stated_at": day})
}

fn rows(a: &Analysis) -> Vec<&Value> {
    a.fixes
        .iter()
        .filter(|f| f["rule"] == "status_line")
        .map(|f| &f["record"])
        .collect()
}

/// Every added row quotes the document verbatim, is an `event` dated by its own message, names its message time and is marked.
fn check(doc: &str, a: &Analysis) {
    for f in a.fixes.iter().filter(|f| f["rule"] == "status_line") {
        let r = &f["record"];
        let q = r["quote"].as_str().unwrap();
        assert!(doc.contains(q), "quote not verbatim: {q:?}");
        assert_eq!(r["kind"], "event");
        assert_eq!(r["sources"], json!(["thread:status_line"]));
        let at = f["basis"]["at"].as_str().unwrap();
        assert_eq!(r["stated_at"].as_str().unwrap(), &at[..10]);
        assert!(
            r["text"].as_str().unwrap().contains(&at[11..16]),
            "no message time in {}",
            r["text"]
        );
        assert!(
            tks_owner_rule::shapes::problem(r, "record").is_none(),
            "bad record {r}"
        );
    }
}

/// (state word, the status the row gets)
const WORDS: [(&str, &str); 8] = [
    ("landing", "done"),
    ("landed", "done"),
    ("cleared", "done"),
    ("healthy", "done"),
    ("stale", "blocked"),
    ("failed", "blocked"),
    ("rolled back", "blocked"),
    ("pending", "open"),
];
/// (lead item, second item) pairs, several identifier shapes
const NAMES: [(&str, &str); 6] = [
    ("QuarrowIngestService", "merge-from-trunk"),
    ("HalvardPortalV3", "east-wave-2-deploy"),
    ("TidewaterDNSCore", "cfg-sync-agent"),
    ("BrindleQueueV2", "nightly-merge-job"),
    ("OsricMetricsHub", "gamma-wave-7"),
    ("PellarAuthBroker", "blue-lane-cutover"),
];

#[test]
fn class_wx_dated_status_change_of_an_item_gets_its_own_row() {
    let mut n = 0;
    for kind in ["chat", "ticket", "mail"] {
        for (i, (lead, item)) in NAMES.iter().enumerate() {
            let (w1, s1) = WORDS[i % WORDS.len()];
            let (w2, _) = WORDS[(i + 3) % WORDS.len()];
            let year = 2029 + (i % 3);
            let day = format!("{year}-0{}-1{}", 1 + i % 8, i % 9);
            let sep = ["; ", ". ", " - "][i % 3];
            let cap = |s: &str| {
                let mut c = s.chars();
                c.next()
                    .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                    .unwrap_or_default()
            };
            // the morning message: the main item's status, then the second item's status in a second clause
            let m1 = format!(
                "*{lead}* - triage: the build queue is blocked on the lint gate{sep}{} {w1}",
                cap(item)
            );
            // the evening message: the second item's newer status (the one the extraction kept)
            let m2 = format!("*{lead}* - update: {item} {w2} (worth a check).");
            let filler = format!("*{lead}* - nothing new on the dashboards.");
            let msgs = vec![
                ("Iris Calloway", format!("{day}T09:0{}", i % 10), m1.clone()),
                ("Iris Calloway", format!("{day}T13:30"), filler),
                ("Iris Calloway", format!("{day}T19:5{}", i % 10), m2.clone()),
            ];
            let doc = thread(kind, &msgs);
            // what the extraction kept: the main item's blocker of the morning and the evening status of the second item
            let recs = vec![
                rec(
                    "blocker",
                    "blocked",
                    &format!("{lead} is blocked on the lint gate."),
                    "the build queue is blocked on the lint gate",
                    &day,
                ),
                rec(
                    "risk",
                    "open",
                    &format!("{item} {w2}."),
                    &format!("{item} {w2} (worth a check)"),
                    &day,
                ),
            ];
            let a = analyse_sl(&doc, &meta(&day), &recs);
            check(&doc, &a);
            let got = rows(&a);
            assert_eq!(got.len(), 1, "{kind} {lead}: {got:?}\n{doc}");
            let r = got[0];
            assert!(
                r["quote"]
                    .as_str()
                    .unwrap()
                    .to_lowercase()
                    .contains(&format!("{item} {w1}")),
                "{r}"
            );
            assert_eq!(r["status"], s1);
            assert_eq!(r["subject"], *lead);
            assert!(r["text"].as_str().unwrap().contains(lead), "{r}");
            assert!(r["stated_by"].as_str().unwrap().contains("Calloway"), "{r}");
            n += 1;
        }
    }
    assert_eq!(n, 18);
}

/// W9-19's shape: the item's status is posted, posted again unchanged, then restated (`stays cleared`) next to another item's news;
/// the extraction kept only the newest message. The first post gets a row; the repeat and the restatement do not.
#[test]
fn class_wx_first_post_of_a_repeated_status_gets_a_row_restatements_do_not() {
    for (i, (lead, item)) in NAMES.iter().enumerate() {
        for kind in ["chat", "ticket"] {
            let day = format!("{}-1{}-0{}", 2029 + i % 3, i % 3, 1 + i % 8);
            let first = format!(
                "*{lead}* - skipped: still green - the {item} deploys cleared on the 2nd and nothing has failed since."
            );
            let third = format!(
                "*{lead}* - skipped: the earlier {item} failure stays cleared and the west-lane-9 deploy succeeded at 13:19Z."
            );
            let msgs = vec![
                ("Ola Brennick", format!("{day}T01:04"), first.clone()),
                ("Ola Brennick", format!("{day}T04:04"), first.clone()),
                ("Ola Brennick", format!("{day}T07:20"), third.clone()),
            ];
            let doc = thread(kind, &msgs);
            let recs = vec![rec(
                "event",
                "done",
                &format!("The {lead} west-lane-9 deploy succeeded at 13:19Z."),
                "the west-lane-9 deploy succeeded at 13:19Z.",
                &day,
            )];
            let a = analyse_sl(&doc, &meta(&day), &recs);
            check(&doc, &a);
            let got = rows(&a);
            assert_eq!(got.len(), 1, "{kind} {lead}: {got:?}");
            assert!(
                got[0]["quote"]
                    .as_str()
                    .unwrap()
                    .contains(&format!("{item} deploys cleared"))
            );
            assert!(
                got[0]["text"].as_str().unwrap().contains(&format!("{day} 01:04")),
                "{}",
                got[0]["text"]
            );
        }
    }
}

/// Near-misses: nothing is added.
#[test]
fn class_wx_near_misses_add_no_status_row() {
    let lead = "QuarrowIngestService";
    let item = "merge-from-trunk";
    let cases: Vec<(&str, String)> = vec![
        ("restated", format!("*{lead}* - {item} still landing.")),
        ("unchanged", format!("*{lead}* - {item} unchanged, stale.")),
        ("same", format!("*{lead}* - same as before: {item} failed.")),
        (
            "conditional",
            format!("*{lead}* - {item} will be green once the lint gate passes."),
        ),
        (
            "forecast",
            format!("*{lead}* - {item} is expected to have landed by Monday."),
        ),
        ("question", format!("*{lead}* - has {item} landed?")),
        (
            "instruction",
            format!("*{lead}* - Confirm {item} is healthy before the retry."),
        ),
        (
            "attribute",
            format!("*{lead}* - the failed sends of {item} are retried hourly."),
        ),
        (
            "quoted",
            format!("*{lead}* - the bot said \"{item} rolled back\" by mistake."),
        ),
        (
            "explanation",
            format!("*{lead}* - That means {item} failed upstream."),
        ),
        (
            "aside",
            format!("*{lead}* - {item} returned NoSuchKey (no template in the revision deployed)."),
        ),
        (
            "sla notice",
            format!("Team Queue {item} failed the First Reply SLA."),
        ),
        (
            "the lead item's own state",
            format!("*{item}* - {item} failed on the lint step."),
        ),
    ];
    for (why, body) in &cases {
        for kind in ["chat", "ticket", "mail"] {
            let msgs = vec![
                (
                    "Iris Calloway",
                    "2030-05-06T09:00".to_string(),
                    format!("*{lead}* - the queue is blocked on the lint gate."),
                ),
                ("Iris Calloway", "2030-05-06T12:00".to_string(), body.clone()),
                (
                    "Iris Calloway",
                    "2030-05-06T15:00".to_string(),
                    format!("*{lead}* - {item} is the next job."),
                ),
            ];
            let doc = thread(kind, &msgs);
            let recs = vec![rec(
                "blocker",
                "blocked",
                &format!("{lead} is blocked."),
                "the queue is blocked on the lint gate",
                "2030-05-06",
            )];
            let a = analyse_sl(&doc, &meta("2030-05-06"), &recs);
            assert!(rows(&a).is_empty(), "{why} {kind}: {:?}", rows(&a));
        }
    }
    // an item named in one message only
    let msgs = vec![
        (
            "Iris Calloway",
            "2030-05-06T09:00".to_string(),
            format!("*{lead}* - the queue is blocked on the lint gate."),
        ),
        (
            "Iris Calloway",
            "2030-05-06T12:00".to_string(),
            "*Nothing* - side-lane-only-once landed.".to_string(),
        ),
    ];
    let doc = thread("chat", &msgs);
    assert_eq!(rows(&analyse_sl(&doc, &meta("2030-05-06"), &[])).len(), 0);
    // the same state of the same item again in a later message
    let msgs = vec![
        (
            "Iris Calloway",
            "2030-05-06T09:00".to_string(),
            format!("*{lead}* - {item} landed."),
        ),
        (
            "Iris Calloway",
            "2030-05-06T12:00".to_string(),
            format!("*{lead}* - {item} landed."),
        ),
    ];
    let doc = thread("chat", &msgs);
    let recs = vec![rec(
        "event",
        "done",
        &format!("{lead}: {item} landed."),
        &format!("{item} landed."),
        "2030-05-06",
    )];
    assert_eq!(rows(&analyse_sl(&doc, &meta("2030-05-06"), &recs)).len(), 0);
}

/// A status a record of the same message already states (by its quote, or by its text with the same state) adds nothing; a record
/// of ANOTHER message with the same words does not cover it (`merge-from-trunk landing` of one service is not another's).
#[test]
fn class_wx_covered_by_its_own_message_only() {
    for (i, (lead, item)) in NAMES.iter().enumerate() {
        let other = NAMES[(i + 1) % NAMES.len()].0;
        let day = format!("2031-0{}-2{}", 1 + i % 8, i % 9);
        let msgs = vec![
            (
                "Iris Calloway",
                format!("{day}T09:02"),
                format!("*{other}* - the gate is blocked on lint. {item} landing."),
            ),
            (
                "Iris Calloway",
                format!("{day}T09:08"),
                format!("*{lead}* - the gate is blocked on tests. {item} landing."),
            ),
            (
                "Iris Calloway",
                format!("{day}T19:51"),
                format!("*{lead}* - {item} looks stale."),
            ),
        ];
        let doc = thread("chat", &msgs);
        let first = format!("{item} landing.");
        // the first message's clause is quoted by a record; the second message's identical clause is not
        let mut recs = vec![
            rec(
                "event",
                "open",
                &format!("{other}: {item} landing."),
                &first,
                &day,
            ),
            rec(
                "risk",
                "open",
                &format!("{lead}: {item} looks stale."),
                &format!("{item} looks stale."),
                &day,
            ),
        ];
        // the quote of the first message's clause also stands in the second message, so the paraphrase must name the lead
        let a = analyse_sl(&doc, &meta(&day), &recs);
        let got = rows(&a);
        assert_eq!(got.len(), 1, "{lead}: {got:?}");
        assert_eq!(got[0]["subject"], *lead);
        // a record of the second message that states the same thing covers it
        recs.push(rec(
            "event",
            "open",
            &format!("{lead}: {item} is landing."),
            "the gate is blocked on tests",
            &day,
        ));
        let a = analyse_sl(&doc, &meta(&day), &recs);
        assert!(rows(&a).is_empty(), "{lead}: {:?}", rows(&a));
    }
}

/// The bound per document, and growth: unrelated messages added to the thread change nothing for the item.
#[test]
fn class_wx_bound_and_growth() {
    let lead = "HalvardPortalV3";
    let mut msgs = Vec::new();
    for k in 0..(MAX_STATUS_LINES + 4) {
        let st = if k % 2 == 0 { "landed" } else { "failed" };
        msgs.push((
            "Ola Brennick",
            format!("2029-07-1{}T0{}:00", k / 10, k % 10),
            format!("*{lead}* - east-wave-{k}-deploy {st}."),
        ));
        msgs.push((
            "Ola Brennick",
            format!("2029-07-1{}T0{}:30", k / 10, k % 10),
            format!("*{lead}* - east-wave-{k}-deploy queued."),
        ));
    }
    let doc = thread("chat", &msgs);
    let a = analyse_sl(&doc, &meta("2029-07-11"), &[]);
    assert_eq!(rows(&a).len(), MAX_STATUS_LINES);
    assert!(a.counts.get("status_line_over_limit").copied().unwrap_or(0) >= 4);
    let base = vec![
        (
            "Iris Calloway",
            "2030-02-03T09:08".to_string(),
            format!("*{lead}* - gate blocked on tests. Merge-from-trunk landing."),
        ),
        (
            "Iris Calloway",
            "2030-02-03T19:51".to_string(),
            format!("*{lead}* - merge-from-trunk looks stale."),
        ),
    ];
    let recs = vec![rec(
        "risk",
        "open",
        &format!("{lead}: merge-from-trunk looks stale."),
        "merge-from-trunk looks stale.",
        "2030-02-03",
    )];
    let want: Vec<String> = rows(&analyse_sl(&thread("chat", &base), &meta("2030-02-03"), &recs))
        .iter()
        .map(|r| r["quote"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(want.len(), 1);
    for extra in [0usize, 5, 30] {
        let mut m = base.clone();
        for j in 0..extra {
            m.insert(
                1,
                (
                    "Pell Dunmore",
                    format!("2030-02-03T1{}:{:02}", j % 6, j % 60),
                    format!("Lunch order {j} is in; the coffee machine works."),
                ),
            );
        }
        let got: Vec<String> = rows(&analyse_sl(&thread("chat", &m), &meta("2030-02-03"), &recs))
            .iter()
            .map(|r| r["quote"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(got, want, "x {extra}");
    }
}

/// A negated state is the opposite state (`no merge-from-trunk has landed since ...` is held, `nothing has failed since` is done),
/// also when a hyphenated name stands between the negation and the state word.
#[test]
fn class_wx_negated_state_is_flipped() {
    let cases = [
        ("no merge-from-trunk has landed since the 3rd", State::Bad),
        ("merge-from-trunk did not get deployed", State::Bad),
        ("east-wave-2-deploy hasn't landed yet", State::Bad),
        ("nothing has failed since", State::Done),
        ("the cfg-sync-agent never recovered", State::Bad),
        ("0 failed deployments", State::Done),
        ("merge-from-trunk landed clean", State::Done),
        ("gamma-wave-7 is not blocked anymore", State::Done),
    ];
    for (text, want) in cases {
        let got = status_states(text);
        assert_eq!(got.first().copied(), Some(want), "{text}: {got:?}");
    }
    // `land` is no state word (`landed`, `landing` are): no reading at all
    let got = status_states("merge-from-trunk did not land");
    assert!(got.is_empty(), "{got:?}");
}

/// WX-4: a state the item already had earlier in the CHANNEL (another document of it: the next day's thread, the next channel-day)
/// is a restatement, and a changed state is a row; a statement of the channel made AFTER the message, or of another channel,
/// suppresses nothing. Growth: statements of unrelated items in the prior change nothing.
#[test]
fn class_wx_channel_restatement_adds_no_row() {
    let chan = |body: String, at: &str, item: &str| {
        let mut t =
            "Source: slack\nSubject: #tidewater-devs: status\nChannel: #tidewater-devs\n\n".to_string();
        t.push_str(&format!("--- Calloway, Iris <iris@example.net> @ {at}:00-08:00\n*Kestrel* - the queue is blocked on the lint gate.\n\n"));
        t.push_str(&format!(
            "--- Calloway, Iris <iris@example.net> @ {at}:30-08:00\n{body}\n\n"
        ));
        t.push_str(&format!(
            "--- Calloway, Iris <iris@example.net> @ {at}:45-08:00\n*Kestrel* - {item} is the next job.\n\n"
        ));
        t
    };
    for (i, (lead, item)) in NAMES.iter().enumerate() {
        let d1 = format!("2030-0{}-1{}", 1 + i % 8, i % 9);
        let d2 = format!("2030-0{}-2{}", 1 + i % 8, i % 9);
        let say = |w: &str| {
            format!(
                "*{lead}* - the gate is blocked on tests. {} {w}.",
                super::status_line::cap_first(item)
            )
        };
        let first = chan(say("healthy"), &format!("{d1}T09:00"), item);
        let prior = status_statements_of(&first, &meta(&d1));
        assert_eq!(channel_of(&first).as_deref(), Some("#tidewater-devs"));
        let recs = vec![rec(
            "blocker",
            "blocked",
            &format!("{lead} is blocked on tests."),
            "the gate is blocked on tests",
            &d2,
        )];
        // the same state the next day: no row with the channel's prior, a row without it
        let again = chan(say("healthy"), &format!("{d2}T09:00"), item);
        assert_eq!(
            rows(&analyse_sl(&again, &meta(&d2), &recs)).len(),
            1,
            "{lead} alone"
        );
        assert_eq!(
            rows(&analyse_with(&again, &meta(&d2), &recs, Some(&prior))).len(),
            0,
            "{lead} restated"
        );
        // a changed state the next day: a row
        let changed = chan(say("stale"), &format!("{d2}T09:00"), item);
        let an = analyse_with(&changed, &meta(&d2), &recs, Some(&prior));
        let got = rows(&an);
        assert_eq!(got.len(), 1, "{lead} changed");
        assert_eq!(got[0]["status"], "blocked");
        // the prior is LATER than the message: it suppresses nothing
        let early = chan(
            say("healthy"),
            &format!("2030-0{}-0{}T09:00", 1 + i % 8, 1 + i % 8),
            item,
        );
        assert_eq!(
            rows(&analyse_with(&early, &meta(&d1), &recs, Some(&prior))).len(),
            1,
            "{lead} later prior"
        );
        // growth: unrelated items' statements in the prior
        for extra in [0usize, 5, 30] {
            let mut p = prior.clone();
            for j in 0..extra {
                p.push(Statement {
                    at: format!("{d1}T1{}:00", j % 10),
                    key: (String::new(), format!("other-lane-{j}-job")),
                    state: State::Done,
                });
            }
            assert_eq!(
                rows(&analyse_with(&again, &meta(&d2), &recs, Some(&p))).len(),
                0,
                "{lead} x {extra}"
            );
            assert_eq!(
                rows(&analyse_with(&changed, &meta(&d2), &recs, Some(&p))).len(),
                1,
                "{lead} x {extra}"
            );
        }
    }
    // a document of no channel has no channel
    assert_eq!(
        channel_of("Subject: RE: Halvard cutover\n\n--- Calloway, Iris @ 2030-01-01T09:00:00Z\nhi\n"),
        None
    );
}

/// WX-2 through the sidecar: two `status_line` rows with the same quote for two items (two services' `Merge-from-trunk landing.`)
/// are both applied; a row repeating a record's quote, or another rule's row of that quote, is not.
#[test]
fn class_wx_same_words_for_two_items_are_two_rows() {
    for (i, (lead, item)) in NAMES.iter().enumerate() {
        let other = NAMES[(i + 2) % NAMES.len()].0;
        let cap = super::status_line::cap_first(item);
        let day = format!("2031-1{}-0{}", i % 3, 1 + i % 8);
        let msgs = vec![
            (
                "Iris Calloway",
                format!("{day}T09:02"),
                format!("*{other}* - the gate is blocked on lint. {cap} landing."),
            ),
            (
                "Iris Calloway",
                format!("{day}T09:08"),
                format!("*{lead}* - the gate is blocked on tests. {cap} landing."),
            ),
            (
                "Iris Calloway",
                format!("{day}T19:51"),
                format!("*{lead}* - {item} looks stale."),
            ),
        ];
        let doc = thread("chat", &msgs);
        let recs = vec![rec(
            "risk",
            "open",
            &format!("{lead}: {item} looks stale."),
            &format!("{item} looks stale."),
            &day,
        )];
        let a = analyse_sl(&doc, &meta(&day), &recs);
        assert_eq!(rows(&a).len(), 2, "{lead}: {:?}", rows(&a));
        let mut out = recs.clone();
        let c = apply_fixes(&mut out, &a.fixes);
        assert_eq!(c.added, a.fixes.len(), "{lead}");
        // a record that already quotes the same words: the status rows of that quote are not applied
        let mut with = vec![rec("event", "done", "x", &format!("{cap} landing."), &day)];
        let c = apply_fixes(&mut with, &a.fixes);
        assert_eq!(c.added, a.fixes.len() - 2, "{lead}");
    }
}

/// WX-5: with the switch off (`analyse_with(.., None)`), no `status_line` row and every other rule's rows unchanged.
#[test]
fn class_wx_switch_off_adds_no_status_row() {
    for (i, (lead, item)) in NAMES.iter().enumerate() {
        let day = format!("2029-0{}-1{}", 1 + i % 8, i % 9);
        let cap = super::status_line::cap_first(item);
        let msgs = vec![
            (
                "Iris Calloway",
                format!("{day}T09:00"),
                format!("*{lead}* - the gate is blocked on tests. {cap} landed."),
            ),
            (
                "Iris Calloway",
                format!("{day}T19:00"),
                format!("*{lead}* - {item} looks stale. 2 open findings as of {day}."),
            ),
        ];
        let doc = thread("chat", &msgs);
        let on = analyse_sl(&doc, &meta(&day), &[]);
        let off = analyse_with(&doc, &meta(&day), &[], None);
        assert!(!rows(&on).is_empty(), "{lead}");
        assert_eq!(rows(&off).len(), 0, "{lead}");
        let other = |a: &Analysis| {
            a.fixes
                .iter()
                .filter(|f| f["rule"] != "status_line")
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(other(&on), other(&off), "{lead}");
    }
}
