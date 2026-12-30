//! `due_resolve` and `owner_fix.analyse_doc`. Expected values were produced by the reference (`tks/due_resolve.py`, `tks/owner_fix.py`,
//! Python 3.9).

use crate::analyse::{ChunkSpan, analyse_doc};
use crate::due_resolve::{
    Kind, apply_fixes, decide, find_phrases, guard_violations, info_from_resolve, patterns_compile,
    period_label,
};
use crate::fix_key;
use serde_json::{Value, json};
use tks_chunker::correspondence::correspondence_blocks;

const DOC: &str = "Source: ticket\nId: 12\nSubject: Irrigation pump stalls\nFrom: pia\nDate: 2026-06-03\n\nThe pump stalls in the afternoon heat.\n\n--- pia @ 2026-06-03T09:00:00Z (reply)\nI'll replace the valve tomorrow. Order the filter by Friday.\nWe should plan the upgrade next week.\n\n--- tomas @ 2026-06-05T10:00:00Z (reply)\nTomas will test the pump EOD today.\nThe report is due by 6/19.\nLet's meet the week of June 15.\n\nOn Wed, Jun 3, 2026, Pia wrote:\n> Ship the part tomorrow.\n";

fn meta() -> Value {
    json!({"date": "2026-06-05", "file": "pump.md"})
}

fn decision(needle: &str, due: &Value, due_raw: &Value, meeting: bool) -> Value {
    let blocks = if meeting {
        Vec::new()
    } else {
        correspondence_blocks(DOC, &meta())
    };
    let b = DOC.find(needle).unwrap();
    let s = DOC[..b].chars().count();
    let rec = json!({"kind": "action", "text": "x", "quote": needle, "due": due, "due_raw": due_raw});
    decide(
        &rec,
        Some((s, s + needle.chars().count())),
        &blocks,
        meeting,
        &meta(),
        "",
    )
    .unwrap()
}

#[test]
fn every_pattern_compiles() {
    assert!(patterns_compile());
}

#[test]
fn phrases_in_running_text() {
    let text =
        "Order the filter by Friday. Plan the upgrade next week; tomorrow's meeting. Q3 review EOD today";
    let got: Vec<(usize, usize, String, Kind, &str)> = find_phrases(&json!(text), false)
        .into_iter()
        .map(|p| (p.start, p.end, p.phrase, p.kind, p.shape))
        .collect();
    assert_eq!(
        got,
        vec![
            (20, 26, "Friday".to_string(), Kind::Day, "weekday"),
            (45, 54, "next week".to_string(), Kind::Period, "period_week_month"),
            (76, 78, "Q3".to_string(), Kind::Period, "period_quarter"),
            (86, 95, "EOD today".to_string(), Kind::Day, "today"),
        ]
    );
}

#[test]
fn a_bare_weekday_needs_a_cue_and_a_possessive_is_no_due() {
    assert_eq!(find_phrases(&json!("see you Friday"), false).len(), 0);
    assert_eq!(find_phrases(&json!("Friday's plan"), false).len(), 0);
    // `relaxed` (a whole `due_raw`) drops the cue test
    assert_eq!(find_phrases(&json!("see you Friday"), true)[0].phrase, "Friday");
    assert_eq!(find_phrases(&json!("Fri"), true).len(), 1);
    assert_eq!(find_phrases(&json!(" by Wed "), true)[0].phrase, "by Wed");
    assert_eq!(find_phrases(&json!(5), false).len(), 0);
    assert_eq!(find_phrases(&json!("  "), false).len(), 0);
}

#[test]
fn period_labels_are_slugs() {
    assert_eq!(period_label("  Next   Week!! "), "next-week");
    assert_eq!(period_label("!!!"), "period");
    assert_eq!(period_label(&"x".repeat(60)), "x".repeat(40));
}

#[test]
fn a_day_phrase_is_resolved_against_the_block_date() {
    let d = decision(
        "I'll replace the valve tomorrow.",
        &Value::Null,
        &Value::Null,
        false,
    );
    assert_eq!(
        d,
        json!({"anchor": "2026-06-03", "basis": "relative_to_block", "confidence": "high",
               "header": "--- pia @ 2026-06-03T09:00:00Z (reply)", "iso": "2026-06-04", "phrase": "tomorrow",
               "reason": "resolved", "resolve": true, "rule": "tomorrow", "source": "quote", "style": "separator"})
    );
    // inside quoted text: the quoted message's own date
    let q = decision("Ship the part tomorrow.", &Value::Null, &Value::Null, false);
    assert_eq!(q["anchor"], "2026-06-03");
    assert_eq!(q["style"], "wrote");
    // a meeting summary: the meeting date
    let m = decision("Order the filter by Friday.", &Value::Null, &Value::Null, true);
    assert_eq!(m["basis"], "relative_to_meeting");
    assert_eq!(m["iso"], "2026-06-12");
}

#[test]
fn only_a_year_less_absolute_date_has_a_direction_of_its_own() {
    let d = decision("The report is due by 6/19.", &Value::Null, &Value::Null, false);
    assert_eq!(d["rule"], "absolute");
    assert_eq!(d["iso"], "2026-06-19");
    assert_eq!(d["direction"], "future");
    let w = decision(
        "Let's meet the week of June 15.",
        &Value::Null,
        &Value::Null,
        false,
    );
    assert_eq!(w["rule"], "week_of");
    assert_eq!(w["iso"], "2026-06-15");
    assert!(w.get("direction").is_none());
}

#[test]
fn a_period_phrase_never_gets_a_day() {
    let d = decision(
        "We should plan the upgrade next week.",
        &Value::Null,
        &Value::Null,
        false,
    );
    assert_eq!(d["reason"], "period");
    assert_eq!(d["resolve"], false);
    assert_eq!(d["label"], "next-week");
    assert_eq!(d["relative_rule"], "period_week_month");
    // rule version 2: a relative period carries its span (first .. last day), period precision
    assert_eq!(
        (d["iso"].clone(), d["end"].clone(), d["confidence"].clone()),
        (json!("2026-06-08"), json!("2026-06-14"), json!("medium"))
    );
}

#[test]
fn an_existing_due_is_never_replaced() {
    let n = "Order the filter by Friday.";
    assert_eq!(
        decision(n, &json!("2026-07-01"), &Value::Null, false),
        json!({"reason": "due_present", "resolve": false})
    );
    assert_eq!(
        decision(n, &Value::Null, &json!("Oct 7"), false),
        json!({"reason": "due_from_raw", "resolve": false})
    );
    assert_eq!(
        decision(
            "The pump stalls in the afternoon heat.",
            &Value::Null,
            &Value::Null,
            false
        ),
        json!({"reason": "no_phrase", "resolve": false})
    );
}

fn records() -> Vec<Value> {
    vec![
        json!({"kind": "action", "text": "replace valve", "quote": "I'll replace the valve tomorrow."}),
        json!({"kind": "action", "text": "plan upgrade", "quote": "We should plan the upgrade next week.", "due_raw": "soon"}),
        json!({"kind": "action", "text": "order filter", "quote": "Order the filter by Friday.", "due": "2026-07-01"}),
    ]
}

fn fixes(recs: &[Value]) -> Vec<Value> {
    let key = |n: usize| fix_key(&recs[n]).unwrap();
    vec![
        json!({"key": key(0), "kind": "due_resolve", "period": false, "iso": "2026-06-04", "rule": "tomorrow", "phrase": "tomorrow",
               "source": "quote", "basis": "relative_to_block", "anchor": "2026-06-03", "confidence": "high",
               "header": "--- pia @ 2026-06-03T09:00:00Z (reply)"}),
        json!({"key": key(1), "kind": "due_resolve", "period": true, "iso": null, "rule": "period_week_month", "phrase": "next week",
               "label": "next-week", "source": "quote", "basis": "relative_to_block", "anchor": "2026-06-03"}),
        json!({"key": key(2), "kind": "due_resolve", "period": false, "iso": "2026-06-05", "rule": "weekday", "phrase": "Friday",
               "source": "quote", "basis": "relative_to_block", "anchor": "2026-06-03"}),
        json!({"key": "zzz", "kind": "due_resolve", "period": true, "rule": "x", "phrase": "x", "basis": "relative_to_doc", "anchor": "2026-06-03"}),
    ]
}

#[test]
fn the_sidecar_is_applied_without_touching_an_existing_due() {
    let mut recs = records();
    let fx = fixes(&recs);
    let counts = apply_fixes(&mut recs, &fx, None, "", true).unwrap();
    assert_eq!(
        counts.to_value(),
        json!({"resolved": 1, "period": 1, "due_present": 1, "unmatched": 1})
    );
    assert_eq!(
        recs[0],
        json!({"date_direction": "future", "due": "2026-06-04", "due_raw": "tomorrow",
               "due_resolve": {"anchor": "2026-06-03", "basis": "relative_to_block", "confidence": "high", "iso": "2026-06-04",
                               "phrase": "tomorrow", "rule": "tomorrow"},
               "due_resolved_postpass": true, "kind": "action",
               "provenance": {"due_resolve_header": "--- pia @ 2026-06-03T09:00:00Z (reply)",
                              "due_resolve_rule": "due_resolve:day_level_phrase_with_anchor", "due_resolve_source": "quote",
                              "due_resolve_version": 2},
               "quote": "I'll replace the valve tomorrow.", "text": "replace valve"})
    );
    assert_eq!(
        recs[1],
        json!({"due_period": true, "due_raw": "soon",
               "due_resolve": {"anchor": "2026-06-03", "basis": "relative_to_block", "confidence": "medium", "period": true,
                               "period_label": "next-week", "phrase": "next week", "rule": "period_week_month"},
               "kind": "action",
               "provenance": {"due_resolve_rule": "due_resolve:day_level_phrase_with_anchor", "due_resolve_source": "quote",
                              "due_resolve_version": 2},
               "quote": "We should plan the upgrade next week.", "text": "plan upgrade"})
    );
    assert_eq!(recs[2], records()[2]);
}

#[test]
fn the_guard_reports_a_sidecar_that_would_change_an_existing_due() {
    let recs = records();
    let fx = fixes(&recs);
    let bad = guard_violations(&recs, &fx, &meta(), DOC).unwrap();
    assert_eq!(bad.len(), 1);
    assert_eq!(bad[0].before, "2026-07-01");
    assert_eq!(bad[0].after.as_deref(), Some("2026-06-05"));
}

#[test]
fn the_validators_view_of_a_stored_basis() {
    let day = json!({"anchor": "2026-06-03", "basis": "relative_to_block", "confidence": "high", "iso": "2026-06-04", "phrase": "tomorrow", "rule": "tomorrow"});
    assert!(
        info_from_resolve(&day, &Value::Null).is_none(),
        "a day without a due is unusable"
    );
    let (iso, info, flag) = info_from_resolve(&day, &json!("2026-06-04")).unwrap();
    assert_eq!(
        (iso.as_deref(), flag),
        (Some("2026-06-04"), "due_resolved_postpass")
    );
    assert_eq!(info["precision"], "day");
    assert_eq!(info["raw"], "tomorrow");
    let per = json!({"anchor": "2026-06-03", "basis": "relative_to_meeting", "period": true, "period_label": "next-week", "phrase": "next week", "rule": "period_week_month"});
    let (iso, info, flag) = info_from_resolve(&per, &Value::Null).unwrap();
    assert_eq!((iso, flag), (None, "due_period"));
    assert_eq!(info["period"], "next-week");
    assert_eq!(info["precision"], "period");
    assert!(info_from_resolve(&per, &json!("2026-06-04")).is_none());
    assert!(info_from_resolve(&Value::Null, &Value::Null).is_none());
}

// ------------------------------------------------------------------------------------------------ owner_fix.analyse_doc

const LIST: &str = "Action Items\n\nRowan | Tomorrow\nPaint the backdrop for act twoRowan\nRehearse the finale scene with the full castTBD | Day after tomorrow\nCollect the costume rentals from the depotTBD | Current sprint\nCheck the PATBD | Next week\nBook the hall for the dress rehearsalTBD | Tomorrow (when Ines returns)\nPrint the programmes and the ticket stubsTBD | Ongoing\n";

#[test]
fn a_free_text_due_after_a_pipe_is_a_tail_and_the_owner_is_patched() {
    let chunks = [ChunkSpan {
        id: "c001".into(),
        start: 0,
        end: LIST.chars().count(),
    }];
    let recs = vec![
        json!({"kind": "action", "text": "Paint the backdrop", "quote": "Paint the backdrop for act two", "due_raw": "Tomorrow", "owner": null}),
    ];
    let found = analyse_doc(LIST, &chunks, &json!({"date": "2026-03-02"}), &recs, None).unwrap();
    assert_eq!(
        (
            found.sections,
            found.items,
            found.mapped,
            found.corrected,
            found.unverified
        ),
        (1, 6, 1, 1, 0)
    );
    assert_eq!(found.fixes[0]["patch"], json!({"owner": "Rowan"}));
    assert_eq!(
        found.fixes[0]["old"],
        json!({"owner": null, "due": null, "due_raw": "Tomorrow"})
    );
}

#[test]
fn a_due_that_belongs_to_another_items_tail_is_cleared() {
    let chunks = [ChunkSpan {
        id: "c001".into(),
        start: 0,
        end: LIST.chars().count(),
    }];
    // the tail glued to the end of `Paint the backdrop for act two` (`Rowan`, no due) belongs to the NEXT item, `Rehearse ...`; the
    // extracted `Current sprint` is the due of ANOTHER item's tail and not one of this item's words: the tail shifted, the due goes
    let recs = vec![
        json!({"kind": "action", "text": "Rehearse the finale", "quote": "Rehearse the finale scene with the full cast",
                           "due_raw": "Current sprint", "owner": "Rowan"}),
    ];
    let found = analyse_doc(LIST, &chunks, &json!({"date": "2026-03-02"}), &recs, None).unwrap();
    assert_eq!(found.corrected, 1);
    assert_eq!(
        found.fixes[0]["patch"],
        json!({"due_raw": null, "due": null, "date_direction": null})
    );
}

#[test]
fn no_list_no_work() {
    let found = analyse_doc(
        "nothing here\n",
        &[],
        &json!({}),
        &[json!({"kind": "action", "text": "x", "quote": "nothing here"})],
        None,
    )
    .unwrap();
    assert_eq!(
        (found.sections, found.items, found.mapped, found.corrected),
        (0, 0, 0, 0)
    );
}

/// RX-1: a record whose due is a day that depends on another day, anchored on a meeting date (synthetic phrases and dates).
fn anchored_decision(quote: &str, due_raw: &Value, date: &str) -> Value {
    let rec = json!({"kind": "action", "text": "x", "quote": quote, "due": null, "due_raw": due_raw});
    decide(
        &rec,
        None,
        &[],
        true,
        &json!({"date": date, "file": "standup.md"}),
        "",
    )
    .unwrap()
}

#[test]
#[allow(clippy::many_single_char_names)] // one verdict per case
fn an_anchored_phrase_resolves_through_the_calendar() {
    // Thanksgiving 2028 is Thursday 11-23, its week 11-20..11-26: the Friday after it is 12-01, not the coming Friday
    let d = anchored_decision(
        "We will close the review by the Friday after the holiday week.",
        &Value::Null,
        "2028-11-10",
    );
    assert_eq!(
        (d["reason"].clone(), d["iso"].clone()),
        (json!("resolved"), json!("2028-12-01"))
    );
    assert_eq!(d["phrase"], "the Friday after the holiday week");
    assert_eq!(d["rule"], "anchored:weekday_after");
    assert_eq!(d["confidence"], "medium");
    // the same phrase in `due_raw`
    let r = anchored_decision(
        "Close the review.",
        &json!("Monday following Thanksgiving week"),
        "2028-11-10",
    );
    assert_eq!(
        (r["iso"].clone(), r["source"].clone()),
        (json!("2028-11-27"), json!("due_raw"))
    );
    // a week around a reference is a period with its span
    let w = anchored_decision(
        "Plan the migration for the week after Labor Day.",
        &Value::Null,
        "2029-08-15",
    );
    assert_eq!(
        (w["reason"].clone(), w["iso"].clone(), w["end"].clone()),
        (json!("period"), json!("2029-09-10"), json!("2029-09-16"))
    );
    // a bound is kept with low confidence and the phrase as written
    let b = anchored_decision(
        "We will pick this up after the holidays.",
        &Value::Null,
        "2029-12-10",
    );
    assert_eq!(
        (b["iso"].clone(), b["confidence"].clone(), b["phrase"].clone()),
        (json!("2030-01-07"), json!("low"), json!("after the holidays"))
    );
    // an uncued bound gives way to another phrase of the record; a cued one (`until after ...`) does not
    let q = anchored_decision(
        "The last sprint before the holiday break is next sprint.",
        &Value::Null,
        "2029-12-03",
    );
    assert_eq!(q["reason"], "period");
    let u = anchored_decision(
        "Tomorrow is busy, so this waits until after the holidays.",
        &Value::Null,
        "2029-12-10",
    );
    assert_eq!(u["phrase"], "after the holidays");
    // a past context is not resolved
    let p = anchored_decision(
        "It was already shipped the Friday after the holiday week.",
        &Value::Null,
        "2028-12-20",
    );
    assert_eq!(p["reason"], "past_context");
}

#[test]
fn a_day_after_a_target_label_resolves_to_the_nearest_year() {
    // C-02 (synthetic): `ECD 12/14` carries no due cue; the reference left the due null
    let doc = "Source: ticket\nId: 9\nSubject: Stale data\nDate: 2026-12-11\n\nWe have sent out the change for approval. ECD 12/14\n\nTarget: 1/5\n\nETA is Mar 30 for the rollout.\n\nThe fix lands 12/14.\n";
    let meta = json!({"date": "2026-12-11", "file": "t.md"});
    let blocks = correspondence_blocks(doc, &meta);
    let run = |needle: &str| {
        let s = doc[..doc.find(needle).unwrap()].chars().count();
        let rec = json!({"kind": "milestone", "text": "x", "quote": needle, "due": null, "due_raw": null});
        decide(
            &rec,
            Some((s, s + needle.chars().count())),
            &blocks,
            false,
            &meta,
            "",
        )
        .unwrap()
    };
    let d = run("We have sent out the change for approval. ECD 12/14");
    assert_eq!(
        (d["resolve"].clone(), d["iso"].clone(), d["rule"].clone()),
        (json!(true), json!("2026-12-14"), json!("absolute_target"))
    );
    assert_eq!(d["confidence"], "medium");
    let d = run("Target: 1/5");
    assert_eq!(
        (d["iso"].clone(), d["confidence"].clone()),
        (json!("2027-01-05"), json!("medium"))
    );
    let d = run("ETA is Mar 30 for the rollout.");
    assert_eq!(d["iso"], "2027-03-30");
    assert!(matches!(d["confidence"].as_str(), Some("medium" | "low")), "{d}");
    // a bare day with no label stays as before
    assert_eq!(run("The fix lands 12/14.")["reason"], "no_phrase");
    // a target label in `due_raw` is the validator's business, as with the reference's `absolute` shape
    let rec =
        json!({"kind": "milestone", "text": "x", "quote": "ECD 12/14", "due": null, "due_raw": "ECD 12/14"});
    assert!(
        crate::due_resolve::choose(&rec)
            .unwrap()
            .is_none_or(|c| c.source != "due_raw")
    );
}
