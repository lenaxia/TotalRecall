//! Synthetic thread documents only (invented names, years 2029-2031): no text of a real document.

use super::*;
use serde_json::json;

fn meta(date: &str) -> Value {
    json!({"date": date, "type": "TICKET"})
}

fn thread() -> String {
    [
        "Source: ticket",
        "Subject: Widget cache returns old rows",
        "Date: 2030-03-12",
        "",
        "The widget cache keeps rows of deleted widgets. Request value: $250 per month.",
        "",
        "| Actor | Type | Permission |",
        "|---|---|---|",
        "| `91827364550` | Account Id | Pipeline -> **Can approve pipelines** |",
        "| `C1` | 54 | 3 |",
        "| `orbit-release-bot` | System Account | Group -> Modify for release builds |",
        "",
        "**This ticket was refreshed on 11 Mar 2030 06:54Z and lists 2 open findings at that moment.**",
        "",
        "--- TicketEngine-Role @ 2030-03-02T01:05:14Z (correspondence)",
        "Team Queue [orbit-team](https://example.invalid/g) failed the Initial Reply SLA. Groups can adjust SLA targets: https://example.invalid/sla",
        "",
        "--- zelpra @ 2030-03-04T22:36:34Z (correspondence)",
        "We plan to run a purge script that removes the old rows. Updated ECD: 3/8.",
        "",
        "--- quorvin @ 2030-03-09T03:03:22Z (correspondence)",
        "The ECD of 3/8 has passed and the change still shows Draft.",
        "",
        "--- zelpra @ 2030-03-10T19:00:00Z (correspondence)",
        "We have sent out the change for approval. ECD 3/14",
        "",
        "--- TicketEngine-Role @ 2030-03-11T18:34:35Z (correspondence)",
        "Team Queue [orbit-team](https://example.invalid/g) failed the Owner Update SLA. Groups can adjust SLA targets: https://example.invalid/sla",
        "",
        "--- yandrel @ 2030-03-11T20:00:00Z (worklog)",
        "Checked the account: no override before (the $250 in the request is only the console pre-fill).",
        "",
    ]
    .join("\n")
}

fn added<'a>(a: &'a Analysis, rule: &str) -> Vec<&'a Value> {
    a.fixes
        .iter()
        .filter(|f| f["kind"] == "add" && f["rule"] == rule)
        .map(|f| &f["record"])
        .collect()
}

#[test]
fn status_banner_is_a_dated_status_row() {
    let a = analyse(&thread(), &meta("2030-03-12"), &[]);
    let r = added(&a, "status_count");
    assert_eq!(r.len(), 1, "{:?}", a.fixes);
    assert_eq!(r[0]["status"], "open");
    assert_eq!(r[0]["stated_at"], "2030-03-11");
    assert!(
        r[0]["text"]
            .as_str()
            .unwrap()
            .starts_with("As of 2030-03-11: This ticket")
    );
    assert!(thread().contains(r[0]["quote"].as_str().unwrap()));
}

#[test]
fn the_newest_sla_notice_with_its_own_date() {
    let a = analyse(&thread(), &meta("2030-03-12"), &[]);
    let r = added(&a, "notice");
    let days: Vec<&str> = r.iter().map(|x| x["stated_at"].as_str().unwrap()).collect();
    assert_eq!(days, ["2030-03-11"], "{r:?}"); // the newest SLA notice is the ticket's SLA state
    assert_eq!(r[0]["stated_by"], "TicketEngine-Role");
}

#[test]
fn a_target_comment_is_a_milestone_with_a_forward_due() {
    let a = analyse(&thread(), &meta("2030-03-12"), &[]);
    let r = added(&a, "target");
    let dues: Vec<&str> = r.iter().map(|x| x["due"].as_str().unwrap()).collect();
    assert_eq!(dues, ["2030-03-14", "2030-03-08"], "{r:?}");
    assert_eq!(r[0]["owner"], "zelpra");
    assert_eq!(r[0]["stated_at"], "2030-03-10");
    // a remark that a target passed is not a target
    assert!(
        r.iter()
            .all(|x| !x["quote"].as_str().unwrap().contains("has passed"))
    );
}

#[test]
fn a_target_across_the_year_end_resolves_forward() {
    let t = "Subject: x\n\nBody text here.\n\n--- zelpra @ 2030-12-20T10:00:00Z (correspondence)\nNew target date: 1/6 for the rollout.\n";
    let a = analyse(t, &meta("2030-12-21"), &[]);
    let r = added(&a, "target");
    assert_eq!(r[0]["due"], "2031-01-06");
}

#[test]
fn table_rows_become_rows_unless_quoted() {
    let a = analyse(&thread(), &meta("2030-03-12"), &[]);
    let r = added(&a, "table_row");
    assert_eq!(r.len(), 2);
    assert_eq!(
        r[0]["text"],
        "Actor: 91827364550; Type: Account Id; Permission: Pipeline -> Can approve pipelines"
    );
    let known = json!({"kind": "event", "text": "x", "quote": "orbit-release-bot got Modify on the group", "status": "done"});
    let a = analyse(&thread(), &meta("2030-03-12"), &[known]);
    assert_eq!(added(&a, "table_row").len(), 1);
}

#[test]
fn a_later_correction_of_an_earlier_value_is_a_row() {
    let a = analyse(&thread(), &meta("2030-03-12"), &[]);
    let r = added(&a, "correction");
    assert_eq!(r.len(), 1, "{:?}", a.fixes);
    assert_eq!(r[0]["stated_by"], "yandrel");
    assert!(
        r[0]["text"]
            .as_str()
            .unwrap()
            .starts_with("Correction (yandrel, 2030-03-11)")
    );
}

#[test]
fn covered_sentences_add_nothing() {
    let recs = vec![
        json!({"kind": "milestone", "text": "zelpra sent the change for approval, ECD 3/14", "status": "planned",
                           "quote": "We have sent out the change for approval. ECD 3/14"}),
    ];
    let a = analyse(&thread(), &meta("2030-03-12"), &recs);
    let r = added(&a, "target");
    assert!(r.iter().all(|x| x["due"] != "2030-03-14"));
}

#[test]
fn a_document_without_messages_gets_no_thread_rows() {
    let t = "Subject: notes\n\n| A | B |\n|---|---|\n| 1 open item as of 2030-01-02 | x |\n";
    let a = analyse(t, &meta("2030-01-03"), &[]);
    assert!(a.fixes.is_empty(), "{:?}", a.fixes);
}

#[test]
fn action_item_lists_with_owner_lines() {
    let t = "Subject: sync\n\nSummary text.\nAction Items\n\nBrenna\nPresent the demo at the review meeting\nOskar\nConnect with Ilsa to understand the research priorities\nOskar\nBrief Dario on the conflict\nDecisions\n\nThe team keeps the plan\n";
    let recs = vec![
        json!({"kind": "action", "text": "Brenna will present the demo", "status": "open",
                           "quote": "Present the demo at the review meeting", "owner": "Brenna"}),
    ];
    let a = analyse(t, &meta("2030-05-01"), &recs);
    let r = added(&a, "action_item");
    assert_eq!(r.len(), 2, "{r:?}");
    assert_eq!(r[0]["owner"], "Oskar");
    assert_eq!(
        r[0]["text"],
        "Oskar will connect with Ilsa to understand the research priorities"
    );
    assert_eq!(
        r[0]["quote"],
        "Connect with Ilsa to understand the research priorities"
    );
    // nothing after the next section
    assert!(r.iter().all(|x| x["quote"] != "The team keeps the plan"));
}

#[test]
fn action_items_with_owner_prefixes() {
    let t = "Subject: sync\n\nNext steps\n- Oskar: Draft the rollout plan for the gateway\n- Brenna: Review the gateway budget numbers\n";
    let a = analyse(t, &meta("2030-05-01"), &[]);
    let r = added(&a, "action_item");
    assert_eq!(r[0]["owner"], "Oskar");
    assert_eq!(r[0]["quote"], "Draft the rollout plan for the gateway");
}

#[test]
fn conditional_done_records() {
    for q in [
        "seems like we are good to go here whne then load is raised again",
        "we are all set for when the traffic is increased again",
        "This will be closed once the fix ships",
        "It is ready if the load comes back",
    ] {
        assert!(conditional_cue(q, "The team found it resolved").is_some(), "{q}");
    }
    for q in [
        "We fixed it once the config was changed",
        "Resolved the issue when the cache was flushed",
        "The rollout completed when traffic returned",
        "Deployed to all regions",
        "then the traffic came back",
    ] {
        assert!(conditional_cue(q, "The team found it resolved").is_none(), "{q}");
    }
}

#[test]
fn a_rule_stated_as_a_condition_is_not_a_condition_for_later() {
    // the text restates a standing rule, it claims no completion
    assert!(
        conditional_cue(
            "Engineers can present only when their lead is unavailable",
            "Engineers present only when their lead is unavailable"
        )
        .is_none()
    );
    assert!(
        conditional_cue(
            "The job stops when the queue is empty",
            "The job stops when the queue is empty"
        )
        .is_none()
    );
}

#[test]
fn owner_lines_with_a_when_column_and_placeholders() {
    let t = "Subject: sync\n\nAction Items\n\nBrenna\nInvestigate whether the stale tickets come through the intake\nOskar | Today\nExplore a batch job for the stale tickets\nTBD | Within 2 days\nLocate and share the governing wiki page\nDecisions\n";
    let a = analyse(t, &meta("2030-05-01"), &[]);
    let r = added(&a, "action_item");
    assert_eq!(r.len(), 3, "{r:?}");
    assert_eq!(r[1]["owner"], "Oskar");
    assert_eq!(
        r[1]["text"],
        "Oskar will explore a batch job for the stale tickets (Today)"
    );
    assert!(r[2]["owner"].is_null());
}

#[test]
fn a_paragraph_after_next_steps_is_not_an_owner_list() {
    let t = "Subject: hi\n\nNext steps\nThank you for your continued work on the goal.\nWe will share more soon.\nBest,\nOskar\n";
    let a = analyse(t, &meta("2030-05-01"), &[]);
    assert_eq!(added(&a, "action_item").len(), 0);
}

#[test]
fn conditional_repair() {
    let rec = json!({"kind": "event", "text": "Team found it resolved", "status": "done",
                     "quote": "seems like we are good to go here whne then load is raised again"});
    assert_eq!(
        repair("x", &rec, None, false),
        Some(Repair::Conditional("when".into()))
    );
    let dec = json!({"kind": "decision", "text": "Team found it resolved", "status": "done",
                     "quote": "seems like we are good to go here whne then load is raised again"});
    assert_eq!(repair("x", &dec, None, false), None);
}

fn reader_test(roles: &[&str]) -> (impl Fn(&str) -> bool, Vec<String>) {
    let names = |s: &str| matches!(s.to_lowercase().as_str(), "oskar" | "oskar vell" | "ovell");
    (names, roles.iter().map(|r| (*r).to_string()).collect())
}

#[test]
fn a_role_the_reader_holds_becomes_the_reader() {
    let (names, roles) = reader_test(&["manager", "team lead"]);
    let mentioned = |t: &str| t.contains("Oskar");
    let r = Reader {
        names: &names,
        mentioned_in: &mentioned,
        roles,
        display: "Oskar Vell".into(),
    };
    let text = "Subject: check-in\n\nOskar was asked to support the team while Dario (the team's regular manager) is away. The interim manager offered to set up a call.\n";
    let rec =
        |owner: &str| json!({"kind": "action", "text": "x", "status": "open", "quote": "y", "owner": owner});
    assert_eq!(
        repair(text, &rec("interim manager"), Some(&r), true),
        Some(Repair::ReaderRole("manager".into(), Some("interim".into())))
    );
    assert_eq!(repair(text, &rec("the manager"), Some(&r), true), None); // Dario holds that role
    assert_eq!(repair(text, &rec("engineering lead"), Some(&r), true), None); // not a configured role
    assert_eq!(repair(text, &rec("team leads"), Some(&r), true), None); // a group the reader is one of
    assert_eq!(repair(text, &rec("Oskar"), Some(&r), true), None); // already the reader
    assert_eq!(repair(text, &rec("interim manager"), Some(&r), false), None); // the document does not name the reader
}

#[test]
fn apply_adds_once_and_is_idempotent() {
    let a = analyse(&thread(), &meta("2030-03-12"), &[]);
    let mut recs: Vec<Value> = Vec::new();
    let c1 = apply_fixes(&mut recs, &a.fixes);
    let n = recs.len();
    assert!(c1.added > 0 && n == c1.added);
    let c2 = apply_fixes(&mut recs, &a.fixes);
    assert_eq!(c2.added, 0);
    assert_eq!(recs.len(), n);
    assert!(
        recs.iter()
            .all(|r| r["sources"][0].as_str().unwrap().starts_with(SOURCE_PREFIX))
    );
}
