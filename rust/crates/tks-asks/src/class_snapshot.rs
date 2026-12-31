//! D3F-1 (debt-pass3 Q1-2): the provenance snapshot of the `my_asks` view. Every class world of this test tree (every `world()` a
//! class test builds, at every `as_of` it reads) is read again at the widest view, every `include_*` on, and each ask's
//! `(rec_id, band, closure, lapsed, involves, progress, conditional, stored_status, due_history)` is compared with the checked-in
//! `snapshots/asks_provenance.jsonl`. It is the guard of every later closure change: a change that moves a basis, a band or a key of
//! a provenance object on any path (waiting, involves and lapsed included, which no golden call lists) fails here.
//!
//! Deterministic: the class tests run in a fixed order, each on its own thread with its own capture, and the worlds are re-read in the
//! order they were built; every read passes its `as_of` (the clock is the test's pinned date), and each world is re-read in a fresh
//! copy built from the same documents and records, so the test's own reads and writes cannot reach the snapshot.
//! `TKS_BLESS_ASKS_SNAPSHOT=1` writes the file instead of comparing (then review the diff).

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::{D, R};

/// The worlds a class test built and the `as_of` dates it read them at, in order.
#[derive(Default)]
pub(super) struct Capture {
    worlds: Vec<(PathBuf, Vec<D>, Vec<R>)>,
    reads: Vec<(usize, String)>,
}

thread_local! {
    static CAPTURE: RefCell<Option<Capture>> = const { RefCell::new(None) };
}

/// `world()` was built (a no-op unless the snapshot is capturing on this thread).
pub(super) fn note_world(root: &Path, docs: &[D], recs: &[R]) {
    CAPTURE.with(|c| {
        if let Some(c) = c.borrow_mut().as_mut() {
            c.worlds.push((root.to_path_buf(), docs.to_vec(), recs.to_vec()));
        }
    });
}

/// A world was read at `as_of` (a no-op unless capturing; a root no `world()` built, a twin copy, is not a class world).
pub(super) fn note_read(root: &Path, as_of: &str) {
    CAPTURE.with(|c| {
        if let Some(c) = c.borrow_mut().as_mut()
            && let Some(i) = c.worlds.iter().position(|w| w.0 == root)
            && !c.reads.iter().any(|r| r.0 == i && r.1 == as_of)
        {
            c.reads.push((i, as_of.to_string()));
        }
    });
}

type ClassTest = fn();

/// Every class test of this tree (`class_tests.rs` and the files it includes), in a fixed order.
const TESTS: &[(&str, ClassTest)] = &[
    (
        "class_done_evidence_closes_ask",
        super::class_done_evidence_closes_ask,
    ),
    (
        "class_not_mine_routes_to_involves",
        super::class_not_mine_routes_to_involves,
    ),
    (
        "class_moved_deadline_supersedes_due",
        super::class_moved_deadline_supersedes_due,
    ),
    (
        "class_asks_total_matches_listed_rows",
        super::class_asks_total_matches_listed_rows,
    ),
    (
        "class_asks_cursor_walk_lists_total",
        super::class_asks_cursor_walk_lists_total,
    ),
    ("class_meeting_marks_partial", super::class_meeting_marks_partial),
    ("class_rules_table", super::class_rules_table),
    (
        "class_false_asks_from_chat_are_not_actions",
        super::class_false_asks_from_chat_are_not_actions,
    ),
    (
        "class_false_asks_leave_the_reader_list",
        super::class_false_asks_leave_the_reader_list,
    ),
    (
        "class_social_talk_is_kept_out_of_the_default_view",
        super::class_social_talk_is_kept_out_of_the_default_view,
    ),
    (
        "class_chat_continuation_closes_ask",
        super::class_chat_continuation_closes_ask,
    ),
    (
        "class_a_future_reply_does_not_finish_an_ask",
        super::class_a_future_reply_does_not_finish_an_ask,
    ),
    (
        "chat::class_short_horizon_promise_lapses",
        super::chat::class_short_horizon_promise_lapses,
    ),
    (
        "chat::class_short_horizon_lapses_without_due_raw",
        super::chat::class_short_horizon_lapses_without_due_raw,
    ),
    (
        "chat::class_chat_clock_time_lapses",
        super::chat::class_chat_clock_time_lapses,
    ),
    (
        "chat::class_suggestion_is_not_an_ask",
        super::chat::class_suggestion_is_not_an_ask,
    ),
    (
        "chat::class_chat_followup_answers_promise",
        super::chat::class_chat_followup_answers_promise,
    ),
    (
        "precision_cases::class_steps_of_one_assignment_are_one_ask",
        super::precision_cases::class_steps_of_one_assignment_are_one_ask,
    ),
    (
        "precision_cases::class_meeting_narrative_restates_its_action_list",
        super::precision_cases::class_meeting_narrative_restates_its_action_list,
    ),
    (
        "precision_cases::class_not_an_ask_grammar",
        super::precision_cases::class_not_an_ask_grammar,
    ),
    (
        "precision_cases::class_reported_future_is_not_an_ask",
        super::precision_cases::class_reported_future_is_not_an_ask,
    ),
    (
        "precision_cases::class_later_words_close_an_ask",
        super::precision_cases::class_later_words_close_an_ask,
    ),
    (
        "precision_cases::class_routed_for_approval_is_an_ask_of_the_reader",
        super::precision_cases::class_routed_for_approval_is_an_ask_of_the_reader,
    ),
    (
        "recall_cases::class_hopeful_firm_commitment_is_an_action",
        super::recall_cases::class_hopeful_firm_commitment_is_an_action,
    ),
    (
        "recall_cases::class_a_pass_along_does_not_finish_an_ask",
        super::recall_cases::class_a_pass_along_does_not_finish_an_ask,
    ),
    (
        "recall_cases::class_a_consent_question_to_the_reader_is_an_ask",
        super::recall_cases::class_a_consent_question_to_the_reader_is_an_ask,
    ),
    (
        "recall_cases::class_a_message_spoken_to_the_reader",
        super::recall_cases::class_a_message_spoken_to_the_reader,
    ),
    (
        "recall_cases::class_one_conversation_is_one_channel_id",
        super::recall_cases::class_one_conversation_is_one_channel_id,
    ),
    (
        "recall_cases::class_a_relative_clause_withdraws_nothing",
        super::recall_cases::class_a_relative_clause_withdraws_nothing,
    ),
    (
        "a6_cases::class_an_offer_a_wish_or_a_status_is_no_commitment",
        super::a6_cases::class_an_offer_a_wish_or_a_status_is_no_commitment,
    ),
    (
        "a6_cases::class_one_meeting_moved_is_one_act",
        super::a6_cases::class_one_meeting_moved_is_one_act,
    ),
    (
        "a6_cases::class_an_answered_question_is_done",
        super::a6_cases::class_an_answered_question_is_done,
    ),
    (
        "a6_cases::class_a_reply_on_another_topic_finishes_nothing",
        super::a6_cases::class_a_reply_on_another_topic_finishes_nothing,
    ),
    (
        "a6_cases::class_a_question_or_a_later_episode_finishes_nothing",
        super::a6_cases::class_a_question_or_a_later_episode_finishes_nothing,
    ),
    (
        "a6b_cases::class_a_question_answered_by_another_is_done",
        super::a6b_cases::class_a_question_answered_by_another_is_done,
    ),
    (
        "a6b_cases::class_a_fallback_offer_for_a_past_day_is_moot",
        super::a6b_cases::class_a_fallback_offer_for_a_past_day_is_moot,
    ),
    (
        "a6b_cases::class_a_routing_ask_handed_off_is_done",
        super::a6b_cases::class_a_routing_ask_handed_off_is_done,
    ),
    (
        "a6b_cases::class_an_act_in_progress_lapses_with_its_day",
        super::a6b_cases::class_an_act_in_progress_lapses_with_its_day,
    ),
    (
        "a6b_cases::class_a_copy_answered_in_its_thread_answers_the_ask",
        super::a6b_cases::class_a_copy_answered_in_its_thread_answers_the_ask,
    ),
    (
        "aw_cases::class_a_request_of_another_is_waiting",
        super::aw_cases::class_a_request_of_another_is_waiting,
    ),
    (
        "aw_cases::class_a_blocker_addressed_to_the_reader_is_an_ask",
        super::aw_cases::class_a_blocker_addressed_to_the_reader_is_an_ask,
    ),
    (
        "ar_cases::class_a_relayed_own_plan_is_no_request",
        super::ar_cases::class_a_relayed_own_plan_is_no_request,
    ),
    (
        "ar_cases::class_an_owner_yes_or_block_settles_a_request",
        super::ar_cases::class_an_owner_yes_or_block_settles_a_request,
    ),
    (
        "ar_cases::class_a_bare_completion_closes_the_readers_promise",
        super::ar_cases::class_a_bare_completion_closes_the_readers_promise,
    ),
    (
        "co_cases::class_pages_of_one_view_are_that_view",
        super::co_cases::class_pages_of_one_view_are_that_view,
    ),
    (
        "ph_cases::class_an_unrowed_dm_question_is_an_ask",
        super::ph_cases::class_an_unrowed_dm_question_is_an_ask,
    ),
    (
        "ph_cases::class_a_request_to_try_the_readers_thing_is_an_ask",
        super::ph_cases::class_a_request_to_try_the_readers_thing_is_an_ask,
    ),
    (
        "ph_cases::class_a_review_handoff_event_is_an_open_ask",
        super::ph_cases::class_a_review_handoff_event_is_an_open_ask,
    ),
    (
        "xd_cases::class_xd_cross_doc_closure_closes_ask",
        super::xd_cases::class_xd_cross_doc_closure_closes_ask,
    ),
    (
        "xd_cases::class_xd_done_not_shown_reopens_promise",
        super::xd_cases::class_xd_done_not_shown_reopens_promise,
    ),
    (
        "cp_cases::class_cp_alternative_ask_settles_with_main_ask",
        super::cp_cases::class_cp_alternative_ask_settles_with_main_ask,
    ),
    (
        "pl_cases::class_pl_lead_in_request_is_listed",
        super::pl_cases::class_pl_lead_in_request_is_listed,
    ),
    (
        "ch_cases::class_ch_chase_reply_is_no_answer",
        super::ch_cases::class_ch_chase_reply_is_no_answer,
    ),
    (
        "ch_cases::class_sx_coaskee_completion_closes_status_ask",
        super::ch_cases::class_sx_coaskee_completion_closes_status_ask,
    ),
    (
        "a9f_cases::class_a9f_arrival_ask_settles_with_its_appointment",
        super::a9f_cases::class_a9f_arrival_ask_settles_with_its_appointment,
    ),
    (
        "a9f_cases::class_a9f_time_promise_kept_by_a_named_time",
        super::a9f_cases::class_a9f_time_promise_kept_by_a_named_time,
    ),
    (
        "a9f_cases::class_a9f_promised_document_sent_closes_promise",
        super::a9f_cases::class_a9f_promised_document_sent_closes_promise,
    ),
    (
        "st_cases::class_st_past_appointment_lapses",
        super::st_cases::class_st_past_appointment_lapses,
    ),
    (
        "ord_cases::class_ord_older_overdue_after_undated",
        super::ord_cases::class_ord_older_overdue_after_undated,
    ),
    (
        "fd_cases::class_fd_finding_closes_investigation",
        super::fd_cases::class_fd_finding_closes_investigation,
    ),
    (
        "sr_cases::class_sr_status_report_is_no_open_ask",
        super::sr_cases::class_sr_status_report_is_no_open_ask,
    ),
    (
        "sr_cases::class_g1_a_may_date_is_a_time_ahead",
        super::sr_cases::class_g1_a_may_date_is_a_time_ahead,
    ),
    (
        "sr_cases::class_ad_a_month_date_with_a_day_of_any_width_is_a_time_ahead",
        super::sr_cases::class_ad_a_month_date_with_a_day_of_any_width_is_a_time_ahead,
    ),
    (
        "sr_cases::class_ad_a_word_that_starts_like_a_month_is_no_date_in_a_status",
        super::sr_cases::class_ad_a_word_that_starts_like_a_month_is_no_date_in_a_status,
    ),
    (
        "a6_cases::class_ad_a_word_that_starts_like_a_month_is_no_date",
        super::a6_cases::class_ad_a_word_that_starts_like_a_month_is_no_date,
    ),
    (
        "d3f_cases::class_social_involves_names_its_document",
        super::d3f_cases::class_social_involves_names_its_document,
    ),
    (
        "d47_cases::class_escalation_deadline_becomes_a_due_ask",
        super::d47_cases::class_escalation_deadline_becomes_a_due_ask,
    ),
    (
        "d47_cases::class_asked_by_defaults_to_sender",
        super::d47_cases::class_asked_by_defaults_to_sender,
    ),
    (
        "d51_cases::class_resolved_item_closes_its_asks",
        super::d51_cases::class_resolved_item_closes_its_asks,
    ),
    (
        "d51_cases::class_asked_by_is_never_a_machine_identity",
        super::d51_cases::class_asked_by_is_never_a_machine_identity,
    ),
    (
        "ak_cases::class_a_first_message_quote_is_read_in_its_message",
        super::ak_cases::class_a_first_message_quote_is_read_in_its_message,
    ),
    (
        "ak_cases::class_an_answer_after_as_of_does_not_close_a_request",
        super::ak_cases::class_an_answer_after_as_of_does_not_close_a_request,
    ),
    (
        "ak_cases::class_a_reopened_ticket_is_not_closed_by_an_earlier_close",
        super::ak_cases::class_a_reopened_ticket_is_not_closed_by_an_earlier_close,
    ),
    (
        "ak_cases::class_a_lapse_without_a_phrase_names_its_basis",
        super::ak_cases::class_a_lapse_without_a_phrase_names_its_basis,
    ),
    (
        "ak_cases::class_a_list_announcement_that_only_asks_to_read_informs",
        super::ak_cases::class_a_list_announcement_that_only_asks_to_read_informs,
    ),
    (
        "ak_cases::class_ag_a_bare_group_word_opening_is_a_group_greeting",
        super::ak_cases::class_ag_a_bare_group_word_opening_is_a_group_greeting,
    ),
    (
        "rx_cases::class_same_item_report_of_ask_or_unshared_context_closes_nothing",
        super::rx_cases::class_same_item_report_of_ask_or_unshared_context_closes_nothing,
    ),
    (
        "rx_cases::class_own_plan_not_answered_by_own_message",
        super::rx_cases::class_own_plan_not_answered_by_own_message,
    ),
    (
        "rx_cases::class_first_message_ask_answered_by_reader_reply",
        super::rx_cases::class_first_message_ask_answered_by_reader_reply,
    ),
    (
        "rx_cases::class_reader_done_after_another_request_finishes_nothing",
        super::rx_cases::class_reader_done_after_another_request_finishes_nothing,
    ),
    (
        "rx_cases::class_waiting_ask_not_finished_by_reader_record",
        super::rx_cases::class_waiting_ask_not_finished_by_reader_record,
    ),
    (
        "sid_cases::class_sid_shared_id_needs_completion_of_asked_act",
        super::sid_cases::class_sid_shared_id_needs_completion_of_asked_act,
    ),
    (
        "sid_cases::class_sid_thread_still_open_reopens_shared_id",
        super::sid_cases::class_sid_thread_still_open_reopens_shared_id,
    ),
    (
        "af3_cases::class_short_ack_quote_no_cross_doc_merge",
        super::af3_cases::class_short_ack_quote_no_cross_doc_merge,
    ),
    (
        "af3_cases::class_decision_with_reader_promise_is_own_ask",
        super::af3_cases::class_decision_with_reader_promise_is_own_ask,
    ),
    (
        "af3_cases::class_xc_counterpart_release_closes_promise",
        super::af3_cases::class_xc_counterpart_release_closes_promise,
    ),
    (
        "af3_cases::class_xc_crossposted_message_reads_every_copy",
        super::af3_cases::class_xc_crossposted_message_reads_every_copy,
    ),
    (
        "af3_cases::class_xc_informing_promise_kept_by_later_message",
        super::af3_cases::class_xc_informing_promise_kept_by_later_message,
    ),
    (
        "dp_cases::class_dp_my_asks_different_objects_are_two_asks",
        super::dp_cases::class_dp_my_asks_different_objects_are_two_asks,
    ),
    (
        "ax2_cases::class_off_topic_reply_answers_no_question",
        super::ax2_cases::class_off_topic_reply_answers_no_question,
    ),
    (
        "ax2_cases::class_quoted_question_is_not_the_reply",
        super::ax2_cases::class_quoted_question_is_not_the_reply,
    ),
    (
        "ax2_cases::class_courtesy_closer_asks_nothing",
        super::ax2_cases::class_courtesy_closer_asks_nothing,
    ),
    (
        "ax2_cases::class_away_message_is_no_answer",
        super::ax2_cases::class_away_message_is_no_answer,
    ),
    (
        "ax2_cases::class_asker_contradicts_done_reply",
        super::ax2_cases::class_asker_contradicts_done_reply,
    ),
    (
        "ax2_cases::class_asker_still_open_voids_every_closer",
        super::ax2_cases::class_asker_still_open_voids_every_closer,
    ),
    (
        "ax2_cases::class_item_subject_starts_the_sentence",
        super::ax2_cases::class_item_subject_starts_the_sentence,
    ),
    (
        "ax2_cases::class_conditional_offer_released_when_another_takes_it",
        super::ax2_cases::class_conditional_offer_released_when_another_takes_it,
    ),
    (
        "ax3_cases::class_short_name_words_keep_two_subjects_apart",
        super::ax3_cases::class_short_name_words_keep_two_subjects_apart,
    ),
    (
        "ax3_cases::class_agreement_or_deferral_answers_no_request",
        super::ax3_cases::class_agreement_or_deferral_answers_no_request,
    ),
];

const KEYS: [&str; 9] = [
    "rec_id",
    "band",
    "closure",
    "lapsed",
    "involves",
    "progress",
    "conditional",
    "stored_status",
    "due_history",
];

/// The widest view of a world at `as_of`, every page, one line per ask (sorted by rec id).
fn widest(docs: &[D], recs: &[R], as_of: &str) -> Vec<Value> {
    let w = super::world(docs, recs);
    let mut rows: Vec<Value> = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut a = json!({"include_done": true, "include_stale": true, "include_involved": true, "include_lapsed": true,
                           "include_waiting": true, "include_own": true, "limit": 200, "max_bytes": 10_000_000});
        if let Some(c) = &cursor {
            a["cursor"] = json!(c);
        }
        let v = super::asks_at(&w.root, as_of, &a);
        for x in v["asks"].as_array().into_iter().flatten() {
            let mut o = Map::new();
            for k in KEYS {
                if let Some(y) = x.get(k) {
                    o.insert(k.to_string(), y.clone());
                }
            }
            rows.push(Value::Object(o));
        }
        match v["next_cursor"].as_str() {
            Some(c) => cursor = Some(c.to_string()),
            None => break,
        }
    }
    rows.sort_by(|a, b| {
        a["rec_id"]
            .as_str()
            .cmp(&b["rec_id"].as_str())
            .then(a.to_string().cmp(&b.to_string()))
    });
    rows
}

/// One class test, captured, then its worlds re-read: its snapshot lines.
fn lines_of(name: &str, f: ClassTest) -> Vec<String> {
    CAPTURE.with(|c| *c.borrow_mut() = Some(Capture::default()));
    f();
    let cap = CAPTURE.with(|c| c.borrow_mut().take()).unwrap_or_default();
    let mut out =
        vec![json!({"test": name, "worlds": cap.worlds.len(), "reads": cap.reads.len()}).to_string()];
    for (i, as_of) in &cap.reads {
        let (_, docs, recs) = &cap.worlds[*i];
        for row in widest(docs, recs, as_of) {
            out.push(json!({"test": name, "world": i, "as_of": as_of, "ask": row}).to_string());
        }
    }
    out
}

/// D3F-1 (class `a closure keeps its provenance`): every class world's asks, at the widest view, carry the band, basis and
/// provenance objects of the checked-in snapshot. Variants: every class test's worlds (wording, names, dates, document kinds, the
/// growth corpora of 0 to 30 unrelated documents they build); the near-misses are their negative worlds, whose asks must keep
/// their open band and no closure. The list of tests is checked against the files, so a new class test joins the snapshot.
#[test]
fn class_asks_provenance_snapshot() {
    // every `#[test] fn class_*` of the tree is listed (a new one must be added to TESTS and the snapshot blessed). debt8-fix SNAP-1:
    // the files are the ones class_tests.rs mounts (`#[path = "<file>"] mod <module>;`), read from its own text, so a new mounted
    // file of class tests cannot be missed by a list of its own.
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let read = |f: &str| std::fs::read_to_string(src.join(f)).unwrap_or_else(|e| panic!("{f}: {e}"));
    let root = read("class_tests.rs");
    let mut files: Vec<(String, String)> = vec![(String::new(), root.clone())];
    let lines: Vec<&str> = root.lines().collect();
    for (k, l) in lines.iter().enumerate() {
        if let Some(f) = l
            .trim()
            .strip_prefix("#[path = \"")
            .and_then(|r| r.strip_suffix("\"]"))
            && let Some(m) = lines
                .get(k + 1)
                .and_then(|n| n.trim().strip_prefix("mod "))
                .and_then(|n| n.strip_suffix(';'))
            && m != "snapshot"
        {
            files.push((m.to_string(), read(f)));
        }
    }
    assert!(
        files.len() > 20,
        "class_tests.rs mounts {} class files",
        files.len() - 1
    );
    let mut found: Vec<String> = Vec::new();
    for (m, text) in &files {
        for part in text.split("#[test]\n").skip(1) {
            let part = part.strip_prefix("pub(super) ").unwrap_or(part);
            if let Some(rest) = part.strip_prefix("fn class_")
                && let Some(end) = rest.find('(')
            {
                let n = format!("class_{}", &rest[..end]);
                found.push(if m.is_empty() { n } else { format!("{m}::{n}") });
            }
        }
    }
    found.sort();
    let mut listed: Vec<String> = TESTS.iter().map(|t| t.0.to_string()).collect();
    listed.sort();
    assert_eq!(found, listed, "every class test of the tree is in the snapshot");

    // run the class tests on a few threads, each with its own capture; collect in TESTS order
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(6));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: std::sync::Mutex<Vec<Option<Vec<String>>>> = std::sync::Mutex::new(vec![None; TESTS.len()]);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let Some((name, f)) = TESTS.get(i) else { break };
                    let lines = lines_of(name, *f);
                    results.lock().unwrap()[i] = Some(lines);
                }
            });
        }
    });
    let mut got = String::new();
    for l in results.into_inner().unwrap().into_iter().flatten().flatten() {
        got.push_str(&l);
        got.push('\n');
    }
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("snapshots/asks_provenance.jsonl");
    if std::env::var_os("TKS_BLESS_ASKS_SNAPSHOT").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &got).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_default();
    if got != want {
        let actual = std::env::temp_dir().join("asks_provenance.actual.jsonl");
        let _ = std::fs::write(&actual, &got);
        let first = got.lines().zip(want.lines()).position(|(a, b)| a != b);
        let (g, w) = first.map_or((None, None), |i| (got.lines().nth(i), want.lines().nth(i)));
        panic!(
            "the my_asks provenance snapshot moved ({} lines, want {}); first difference at line {:?}:\n got: {:?}\nwant: {:?}\nfull output: {}\n(bless with TKS_BLESS_ASKS_SNAPSHOT=1 after checking every changed line)",
            got.lines().count(),
            want.lines().count(),
            first.map(|i| i + 1),
            g,
            w,
            actual.display()
        );
    }
}
