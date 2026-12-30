use crate::rules::phrases::{default_lexicon, head_type, task_phrase};
use crate::rules::predicate::{depends_rewrite, owns_mismatch, stale_plan};
use chrono::NaiveDate;

#[test]
fn task_phrases_and_heads() {
    let lex = default_lexicon();
    assert_eq!(
        task_phrase("fix for the hose leak tests", None, lex),
        Some("imperative")
    );
    assert_eq!(task_phrase("Support Garden Lens", None, lex), None);
    assert_eq!(
        task_phrase("Bram to send the seed order to Ada", None, lex),
        Some("owner_to_verb")
    );
    assert_eq!(head_type("compost sorting pipeline"), Some("Service"));
    assert_eq!(head_type("Pump Deployment to Shed 2"), Some("Project"));
}

#[test]
fn predicate_rules() {
    let w = depends_rewrite(
        "Kelp Farm is a prerequisite for the Drip Controller.",
        ["Kelp Farm"],
        ["Drip Controller"],
    )
    .unwrap();
    assert_eq!((w.swap, w.cue.as_str()), (true, "a prerequisite for"));
    assert!(
        owns_mismatch(
            "Ada was named the owner for the write-up related to the Rain Gauge outage",
            ["Rain Gauge"]
        )
        .is_some()
    );
    let d = NaiveDate::from_ymd_opt(2026, 11, 10);
    assert!(stale_plan("ZORB Deployment | 7/31/2020", None, d).is_some());
    assert!(stale_plan("Target date: 2026-12-01", Some("2026-12-01"), d).is_none());
}
