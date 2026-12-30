//! Class test of MS-1 (`sections::label`, blind audit #6 W2-04, a DEV set): a meeting-summary row stands under the topic line above
//! it, whatever the heading form (plain topic line, Markdown, bold, a long topic with a parenthesis), as many prose paragraphs below
//! it as there are; near-misses that must carry no label (a recording-time heading only, a section every meeting has, an owner cell, a
//! sentence with no stop, a list item of a table whose layout was lost, a head line); a corpus-growth variant (unrelated topics before
//! and after). Invented names, years 2029-2031.
#![allow(clippy::unwrap_used, clippy::too_many_lines, clippy::format_push_string)] // class tests: a table of synthetic variants

use super::label;

const CLOCK: &str = "# 00:41:07 [10:02 AM - 10:44 AM PST]";

fn doc(body: &str) -> String {
    format!(
        "Source: meeting-summary\nId: AAQk-ossory-2030\nSubject: Meeting summary: Larch weekly\nDate: 2030-03-04\n\n{CLOCK}\n\n{body}\n"
    )
}

/// (variant, body, quote, expected label)
fn cases() -> Vec<(&'static str, String, &'static str, Option<&'static str>)> {
    vec![
        (
            "plain topic line, no blank lines",
            doc(
                "Brisk canary goal — green\nThe Brisk canary passed its soak in two regions.\nQuarry and Tidewell risk detectors goal\nSeveral milestone dates sit close together. The Pellow teams that build the reference set committed to finishing by March 16th.\nWexcombe cutover goal\nThe cutover is planned.",
            ),
            "The Pellow teams that build the reference set committed",
            Some("Quarry and Tidewell risk detectors goal"),
        ),
        (
            "markdown heading",
            doc(
                "## Saltash migration (yellow)\n\nThe migration is waiting on two approvals.\n\nThe Ivel callers have one week to answer.",
            ),
            "The Ivel callers have one week to answer.",
            Some("Saltash migration (yellow)"),
        ),
        (
            "bold heading",
            doc(
                "**Fenwick dashboard review**\nLatency spikes were traced to the Ossory cache.\nThe owners will add an alarm by April 2nd.",
            ),
            "The owners will add an alarm by April 2nd.",
            Some("Fenwick dashboard review"),
        ),
        (
            "a long topic with a parenthesis",
            doc(
                "Larch (Linked Archive) application recommendations and reference dataset (goal 4, yellow/red, potential miss)\nThe team has 31 reference items against a target of 50.\nThe dataset is built from expert answers.",
            ),
            "The dataset is built from expert answers.",
            Some(
                "Larch (Linked Archive) application recommendations and reference dataset (goal 4, yellow/red, potential miss)",
            ),
        ),
        (
            "three paragraphs below the topic",
            doc(
                "Tidewell latency incident\n\nThe incident lasted 41 seconds.\n\nNo customer saw an error.\n\nA quota increase was requested for the Tidewell index.",
            ),
            "A quota increase was requested for the Tidewell index.",
            Some("Tidewell latency incident"),
        ),
        (
            "nearest of nested headings",
            doc(
                "## Quarry program\n\nQuarry builds — status\nTwo builds failed on flaky tests.\nThe Quarry team will rerun them on Friday.",
            ),
            "The Quarry team will rerun them on Friday.",
            Some("Quarry builds — status"),
        ),
        // near-misses
        (
            "only the recording-time heading",
            doc("The meeting opened with a review of the Ossory alarms.\nThe Ossory owners will tune them."),
            "The Ossory owners will tune them.",
            None,
        ),
        (
            "a section every meeting has",
            doc("Action items\n\n- Ysolde to rotate the Pellow keys.\n\nThe rotation is due in May."),
            "The rotation is due in May.",
            None,
        ),
        (
            "an owner cell of a lost table",
            doc(
                "Action Items\n\nYsolde\nRotate the Pellow keys before the audit\nCaspian | Today\nReview the Brisk alarms",
            ),
            "Review the Brisk alarms",
            None,
        ),
        (
            "a sentence with no stop",
            doc("Delta work will be handled by Caspian\nThe Wexcombe migration needs a second reviewer."),
            "The Wexcombe migration needs a second reviewer.",
            None,
        ),
        (
            "a list item whose cells were glued",
            doc(
                "Push the Saltash shadow CR for review todayYsolde\nRun the Ivel load tests this morning and send the numbers to the channel before noon.",
            ),
            "Run the Ivel load tests this morning",
            None,
        ),
        (
            "an item between items",
            doc(
                "Rotate the Pellow keys before the auditCaspian | Today\nRun the Ivel load tests\nCheck the Fenwick alarm thresholds against the gamma numbers and report back in the channel today.",
            ),
            "Check the Fenwick alarm thresholds",
            None,
        ),
        (
            "the quote is not in the text",
            doc("Brisk canary goal — green\nThe Brisk canary passed."),
            "The Larch canary failed twice.",
            None,
        ),
    ]
}

/// MS-1 (class `a meeting row stands under the topic above it`).
#[test]
fn class_a_meeting_row_stands_under_the_topic_above_it() {
    for (name, text, quote, want) in cases() {
        assert_eq!(label(&text, Some(quote)).as_deref(), want, "{name}");
        // growth: unrelated topics after the row's own (and, for a row with a topic, before it too) leave its label
        let mut grown = String::new();
        for g in 0..30 {
            grown.push_str(&format!(
                "Ossory topic {g} review\nThe Ossory topic {g} was discussed at length.\n\n"
            ));
        }
        let body = text.split_once(&format!("{CLOCK}\n\n")).unwrap().1;
        let before = if want.is_some() { grown.as_str() } else { "" };
        let big = doc(&format!(
            "{before}{body}\n\n{grown}Growth tail topic\nThe tail was discussed."
        ));
        assert_eq!(label(&big, Some(quote)).as_deref(), want, "{name} (+30 topics)");
    }
}

/// MS-1 (the store side): the labels of a meeting's rows are written when they are applied (`assign`), and for stored rows by a
/// plan / apply / undo round trip that converges and restores the sidecar; a document that is no meeting gets none. Invented names.
#[test]
fn class_meeting_labels_are_stored_and_undone() {
    use serde_json::json;
    use tks_store::{OpenMode, SqliteStore, Store};
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("ws");
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::create_dir_all(root.join("out")).unwrap();
    std::fs::write(root.join("seed.json"), "{}").unwrap();
    let wj = json!({"created_at": "2030-01-01T00:00:00Z", "location": {"backend": "sqlite", "path": "tks.db"}, "name": "ws",
                    "ontology_version": 5, "poc": {"corpus_dir": ".", "out_dir": "out"}, "policies": {"poc": {"owner": "btull"}}});
    std::fs::write(root.join("workspace.json"), wj.to_string()).unwrap();
    let meeting = doc(
        "Quarry and Tidewell risk detectors goal\nThe Pellow teams committed to finish by March 16th.\nBrisk canary goal\nThe canary passed.",
    );
    let chat = "Source: slack\nChannel: #brisk\n\n--- Rook, Caspian <crook@example.com> @ 2030-03-04T09:00:00Z\nBrisk canary goal\nThe canary passed.\n";
    std::fs::write(root.join("docs/ms-20300304-01.md"), &meeting).unwrap();
    std::fs::write(root.join("docs/sl-20300304-01.md"), chat).unwrap();
    let man = json!({"ms-20300304-01": {"file": "ms-20300304-01.md", "type": "STT_SUMMARY", "date": "2030-03-04"},
                     "sl-20300304-01": {"file": "sl-20300304-01.md", "type": "RAW_TRANSCRIPT", "date": "2030-03-04"}});
    std::fs::write(root.join("manifest.json"), man.to_string()).unwrap();
    let ws = tks_workspace::Workspace::open(&root, false, None).unwrap();
    let st = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, "2031-01-10T00:00:00Z").unwrap();
    for (id, d, q) in [
        (
            "r1",
            "ms-20300304-01",
            "The Pellow teams committed to finish by March 16th.",
        ),
        ("r2", "ms-20300304-01", "The canary passed."),
        ("r3", "sl-20300304-01", "The canary passed."),
    ] {
        st.execute(
            "INSERT INTO commitments (rec_id, kind, text, status, source_doc, observed_at, quote, extractor_ver) VALUES (?,?,?,?,?,?,?,?)",
            &[json!(id), json!("action"), json!(q), json!("open"), json!(d), json!("2030-03-04"), json!(q), json!("t")],
        )
        .unwrap();
    }
    // at apply time
    let n = super::assign(
        &ws,
        &meeting,
        &man["ms-20300304-01"],
        &[("r1".into(), "The Pellow teams committed".into())],
    )
    .unwrap();
    assert_eq!(n, 1);
    assert_eq!(
        super::load(&ws.corpus_out()).get("r1").map(String::as_str),
        Some("Quarry and Tidewell risk detectors goal")
    );
    assert_eq!(
        super::assign(
            &ws,
            chat,
            &man["sl-20300304-01"],
            &[("r3".into(), "The canary passed.".into())]
        )
        .unwrap(),
        0,
        "not a meeting"
    );
    // stored rows: plan, apply, converge, undo
    let p = super::plan(&st, &ws).unwrap();
    assert_eq!(p["counts"]["meeting_rows"], json!(2));
    assert_eq!(p["counts"]["set"], json!(1), "{p}");
    let undo = tmp.path().join("undo.json");
    super::apply(&ws, &p, &undo).unwrap();
    let m = super::load(&ws.corpus_out());
    assert_eq!(m.get("r2").map(String::as_str), Some("Brisk canary goal"));
    assert!(!m.contains_key("r3"));
    assert_eq!(super::plan(&st, &ws).unwrap()["rows"], json!([]), "converges");
    super::undo(&ws, &undo).unwrap();
    let m = super::load(&ws.corpus_out());
    assert_eq!(m.len(), 1, "undo restores the sidecar as it was: {m:?}");
}
