//! Class-level test of WD-1 on the question side (wording): [`crate::frame::unframe`]. Invented names.
#![allow(clippy::unwrap_used, clippy::panic)]

use crate::frame::unframe;

/// `class_a_request_frame_is_not_the_question` (WD-1): frames of every shape are removed and the question is kept as written; a
/// verb that is the question's topic, or a frame word inside the question, stays.
#[test]
fn class_a_request_frame_is_not_the_question() {
    let cases = [
        (
            "Can you remind me when the Halvard cutover is due?",
            "When the Halvard cutover is due?",
        ),
        (
            "Could you please show me what ibrandt worked on today?",
            "What ibrandt worked on today?",
        ),
        (
            "Quick check: is anything from the Larkspur standups still waiting on me?",
            "Is anything from the Larkspur standups still waiting on me?",
        ),
        (
            "Can you walk me step by step through how the Quillon cache refresh works?",
            "How the Quillon cache refresh works?",
        ),
        (
            "Give me a quick rundown of the Marrow gateway rollout",
            "The Marrow gateway rollout",
        ),
        ("Catch me up on Ivo Brandt", "On Ivo Brandt"),
        (
            "I need to understand why the Ferrow pipeline keeps failing",
            "Why the Ferrow pipeline keeps failing",
        ),
        (
            "I'd like to know who owns the Quillon cache",
            "Who owns the Quillon cache",
        ),
        (
            "I'm wondering whether the Halvard cutover slipped",
            "The Halvard cutover slipped",
        ),
        (
            "Could you check whether the Marrow gateway fix landed?",
            "The Marrow gateway fix landed?",
        ),
        (
            "Explain how the Halvard cutover checklist gets updated",
            "How the Halvard cutover checklist gets updated",
        ),
        (
            "Do you know who is running the Larkspur ops sync?",
            "Who is running the Larkspur ops sync?",
        ),
        (
            "Can you fill me in on what changed for the Ferrow pipeline?",
            "What changed for the Ferrow pipeline?",
        ),
        (
            "Please tell me what Ivo Brandt asked for",
            "What Ivo Brandt asked for",
        ),
        (
            "Could you give me an overview of the Quillon cache design?",
            "The Quillon cache design?",
        ),
        (
            "Can you bring me up to speed on the Halvard cutover?",
            "The Halvard cutover?",
        ),
    ];
    for (q, want) in cases {
        assert_eq!(unframe(q).as_deref(), Some(want), "{q}");
    }
    let near = [
        "Did Ivo Brandt show the demo to Larkspur squad?",
        "What did Ivo Brandt explain to the customer?",
        "Where is the walk-through doc for the Halvard cutover?",
        "Can you merge the Quillon cache runbooks?",
        "Show the Halvard checklist to the squad?",
        "Check status of the Marrow gateway?",
        "Who gave the Larkspur rundown on Friday?",
        "Can we hit the Halvard cutover date?",
        "Can you?",
        "Quick check",
    ];
    for q in near {
        assert_eq!(unframe(q), None, "{q}");
    }
}
