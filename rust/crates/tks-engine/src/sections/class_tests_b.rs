//! Class tests of MS-1b (`sections::label`, the ms1-review of every MS-1 label; blind audits #4-#6 are DEV sets): the rule-defect
//! classes the review found, each with synthetic variants and near-misses that must keep their label, and a corpus-growth variant
//! (30 unrelated topics before and after). Invented names, years 2029-2031.
#![allow(clippy::unwrap_used, clippy::too_many_lines, clippy::format_push_string)] // class tests: a table of synthetic variants

use super::label;

const CLOCK: &str = "# 00:12:44 [09:00 AM - 09:45 AM PST]";

fn doc(body: &str) -> String {
    format!(
        "Source: meeting-summary\nId: AAQk-pellow-2031\nSubject: Meeting summary: Quarry sync\nDate: 2031-02-11\n\n{CLOCK}\n\n{body}\n"
    )
}

/// A topic with two prose paragraphs; the row below it.
fn topic(head: &str) -> String {
    format!(
        "Brisk canary goal\nThe Brisk canary passed its soak in two regions.\n{head}\nThe Wexcombe owners described the state of the work in some detail and agreed to report.\nThe Wexcombe owners will send the numbers by June 4th, 2030."
    )
}

const ROW: &str = "The Wexcombe owners will send the numbers by June 4th, 2030.";

type Case = (&'static str, String, &'static str, Option<&'static str>);

fn check(cases: Vec<Case>) {
    for (name, text, quote, want) in cases {
        assert_eq!(label(&text, Some(quote)).as_deref(), want, "{name}");
        let mut grown = String::new();
        for g in 0..30 {
            grown.push_str(&format!(
                "Ossory topic {g} review\nThe Ossory topic {g} was discussed at length.\n\n"
            ));
        }
        let body = text.split_once(&format!("{CLOCK}\n\n")).unwrap().1;
        let big = doc(&format!(
            "{grown}{body}\n\n{grown}Growth tail topic\nThe tail was discussed."
        ));
        assert_eq!(label(&big, Some(quote)).as_deref(), want, "{name} (+30 topics)");
    }
}

/// MS-1b-1 (class `a decorated generic section is generic`): a heading led by a generic section's head word whose other words are
/// words of such sections gives no label, in any decoration; one word naming a subject keeps it.
#[test]
fn class_a_decorated_generic_section_is_generic() {
    let none = [
        "Open questions and unresolved points",
        "Next steps and follow-up sessions",
        "Next Steps & Follow-ups",
        "Miscellaneous items and open questions",
        "## Action items and next steps",
        "**Follow-up items and timeline**",
        "Other business",
        "Closing remarks",
    ];
    let keep = [
        "Open questions on Larch billing",
        "Next sprint planning for Quarry",
        "Action items review for the Brisk cutover",
        "Risks in the Saltash rollout",
        "Miscellaneous Fenwick carryover items",
    ];
    let mut cases: Vec<Case> = none.iter().map(|h| (*h, doc(&topic(h)), ROW, None)).collect();
    for h in keep {
        let want = h.trim_start_matches('#').trim().trim_matches('*');
        cases.push((h, doc(&topic(h)), ROW, Some(want)));
    }
    check(cases);
}

/// MS-1b-2 (class `an attendee block is no topic and ends the one above`): an attendee header, an attendance count, a glued attendee
/// table, or a row after such a block gives no label; a heading or a sentence that only starts with such a word keeps its topic.
#[test]
fn class_an_attendee_block_is_no_topic() {
    let cases: Vec<Case> = vec![
        (
            "header and count",
            doc("Brisk canary goal\nThe canary passed.\n\nInternal participants\n7/12 joined\n"),
            "7/12 joined",
            None,
        ),
        (
            "glued attendee table after the last topic",
            doc(
                "Brisk canary goal\nThe canary passed its soak.\n\n                    Internal participants5/5 joinedNAMEALIASROLEYsolde MarrowysmarrowSr. EngineerCaspian Rook",
            ),
            "Internal participants5/5 joinedNAMEALIASROLEYsolde Marrow",
            None,
        ),
        (
            "a row after an attendee line",
            doc(
                "Brisk canary goal\nThe canary passed its soak.\nAttendees: Ysolde Marrow, Caspian Rook\nThe Brisk owners will widen the canary by May 3rd, 2029.",
            ),
            "The Brisk owners will widen the canary",
            None,
        ),
        (
            "a counted header",
            doc("Quarry sync\nThe sync ran long.\nParticipants (4)\nYsolde, Caspian, Odile and Brannoc"),
            "Ysolde, Caspian, Odile and Brannoc",
            None,
        ),
        (
            "external count",
            doc("Larch review\nThe review is done.\nExternal participants\n2/3 joined"),
            "2/3 joined",
            None,
        ),
        (
            "glued attendance",
            doc("Larch review\nThe review is done.\nAttendance12/30 joined"),
            "Attendance12/30 joined",
            None,
        ),
        // near-misses
        (
            "a topic about participants",
            doc(&topic("Participants feedback on the Larch survey")),
            ROW,
            Some("Participants feedback on the Larch survey"),
        ),
        (
            "a sentence that starts with the word",
            doc(
                "Fenwick dashboard review\nParticipants joined from three offices and agreed on the plan.\nThe Fenwick owners will add an alarm by April 2nd, 2030.",
            ),
            "The Fenwick owners will add an alarm",
            Some("Fenwick dashboard review"),
        ),
        (
            "a topic about attendance",
            doc(&topic("Attendance tracking rollout")),
            ROW,
            Some("Attendance tracking rollout"),
        ),
    ];
    check(cases);
}

/// MS-1b-3 (class `a heading that starts with no capital`): a heading line that starts with punctuation or a lower-case word is told by
/// its layout (after a finished paragraph, before a longer one); a wrapped prose line is passed over.
#[test]
fn class_a_heading_that_starts_with_no_capital() {
    let heads = [
        ".net runtime upgrade for the Quarry workers",
        ".org versus .io naming for the Brisk portal",
        "iOS crash triage for the Fenwick app",
        "xRelay bridge cutover (yellow)",
        "(Optional) Saltash archive cleanup",
        "\"Ossory\" naming review",
    ];
    let mut cases: Vec<Case> = heads
        .iter()
        .map(|h| (*h, doc(&topic(h)), ROW, Some(*h)))
        .collect();
    cases.push((
        "a wrapped prose line",
        doc("Brisk canary goal\nThe canary passed its soak in two regions.\nlater checks are planned once the second region\nreports its numbers to the Brisk owners in the weekly channel post.\nThe Brisk owners will widen the canary by May 3rd, 2029."),
        "The Brisk owners will widen the canary",
        Some("Brisk canary goal"),
    ));
    cases.push((
        "no prose after it",
        doc("Brisk canary goal\nThe canary passed its soak in two regions.\nnext region rollout after the freeze\nWider.\nThe Brisk owners will widen the canary by May 3rd, 2029 and report the numbers."),
        "The Brisk owners will widen the canary",
        Some("Brisk canary goal"),
    ));
    check(cases);
}

/// MS-1b-4 (class `glued list items are no heading`): two `key: value` items glued by a lost line break are a list line; one
/// `key: value` heading or a CamelCase name keeps its label.
#[test]
fn class_glued_list_items_are_no_heading() {
    let none = [
        "North and East: weekly refreshSouth: daily refresh",
        "Alpha tier: 3 replicasBeta tier: 1 replica",
        "Quarry: done in MarchTidewell: blocked on review",
        "Primary region: two zonesBackup region: one zone",
        "Owner: YsoldeReviewer: Caspian",
        "Gold set: 31 itemsSilver set: 12 items",
    ];
    let mut cases: Vec<Case> = none.iter().map(|h| (*h, doc(&topic(h)), ROW, None)).collect();
    for h in [
        "Ops win: Brisk scaling event (yellow)",
        "Larch rollout: the PowerGrid migration",
    ] {
        cases.push((h, doc(&topic(h)), ROW, Some(h)));
    }
    check(cases);
}

/// MS-1b-5 (class `a heading about the meeting itself is generic`, orchestrator decision): its context, purpose, format, agenda,
/// logistics, attendance or introductions name no subject; a subject word keeps the label.
#[test]
fn class_a_heading_about_the_meeting_itself_is_generic() {
    let none = [
        "Meeting context and purpose",
        "Meeting format and agenda overview",
        "Logistics and attendance",
        "Introductions and background",
        "Meeting logistics and next steps",
        "Context and purpose of the meeting",
    ];
    let mut cases: Vec<Case> = none.iter().map(|h| (*h, doc(&topic(h)), ROW, None)).collect();
    for h in [
        "Background and architecture of the Quarry pipeline",
        "Meeting summarization settings for Larch",
        "Context window limits in the Brisk agent",
    ] {
        cases.push((h, doc(&topic(h)), ROW, Some(h)));
    }
    check(cases);
}

/// MS-1b-6 (class `a quote that opens a heading stands under it`): a row whose quote is the heading line of a topic (prose follows it)
/// stands under that topic, not the one before; a line of an action table keeps no label of its own.
#[test]
fn class_a_quote_that_opens_a_heading_stands_under_it() {
    let heads = [
        "Larch reference dataset goal (goal 4, yellow)",
        "Saltash migration (red, potential miss)",
        "Quarry builds — status",
        "Tidewell latency incident",
        "Fenwick dashboard review",
        "Ivel onboarding goal",
    ];
    let mut cases: Vec<Case> = heads
        .iter()
        .map(|h| {
            let body = format!("Brisk canary goal\nThe Brisk canary passed its soak in two regions.\n{h}\nThe work is tracked weekly and the owners described its state in some detail.");
            (*h, doc(&body), *h, Some(*h))
        })
        .collect();
    cases.push((
        "an action table line",
        doc("Action items\nShip the Larch fix to gamma\nTBD\nReview the Brisk alarms with the owners\nTBD"),
        "Review the Brisk alarms with the owners",
        None,
    ));
    check(cases);
}
