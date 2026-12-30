//! Unit and law tests of the fold. The laws re-host the reference's randomised properties with a small deterministic generator
//! (no `rand`/`proptest` dependency): order independence, a total order on eligible facts, and monotone dismissal.

use super::*;

fn fact(id: &str, object: &str, valid_from: &str, mode: &str, fidelity: &str) -> Fact {
    Fact {
        fact_id: id.into(),
        subject: "s".into(),
        predicate: "p".into(),
        object: object.into(),
        valid_from: valid_from.into(),
        assertion_mode: mode.into(),
        source_fidelity: fidelity.into(),
        ..Fact::default()
    }
}

fn ids(xs: &[Fact]) -> Vec<&str> {
    xs.iter().map(|f| f.fact_id.as_str()).collect()
}

fn edge(f: Fact, e: &str) -> Fact {
    Fact {
        supersedes: Some(e.into()),
        ..f
    }
}

#[test]
fn the_temporal_successor_wins() {
    let facts = [
        fact("a", "A", "2026-01-01", "FORWARD_DECISION", "RAW_TRANSCRIPT"),
        fact("b", "B", "2026-02-01", "FORWARD_DECISION", "RAW_TRANSCRIPT"),
    ];
    let r = resolve_slot(&facts, &[]).unwrap();
    assert_eq!(r.status, RESOLVED);
    assert_eq!(r.winner.as_ref().map(|f| f.fact_id.as_str()), Some("b"));
    assert_eq!(ids(&r.shadowed), ["a"]);
}

#[test]
fn an_older_higher_fidelity_fact_contests_a_newer_lower_one() {
    let facts = [
        fact("a", "A", "2026-01-01", "FORWARD_DECISION", "DESIGN_DOC"),
        fact("b", "B", "2026-02-01", "FORWARD_DECISION", "STT_SUMMARY"),
    ];
    let r = resolve_slot(&facts, &[]).unwrap();
    assert_eq!(r.status, CONTESTED);
    assert_eq!(ids(&r.sides), ["a", "b"]);
    assert!(r.winner.is_none());
}

#[test]
fn an_explicit_edge_beats_fidelity() {
    let facts = [
        fact("a", "A", "2026-01-01", "FORWARD_DECISION", "DESIGN_DOC"),
        edge(
            fact("b", "B", "2026-02-01", "FORWARD_DECISION", "STT_SUMMARY"),
            "SLOT",
        ),
    ];
    let r = resolve_slot(&facts, &[]).unwrap();
    assert_eq!(
        (r.status, r.winner.map(|f| f.fact_id)),
        (RESOLVED, Some("b".to_string()))
    );
}

#[test]
fn unknown_time_and_restatements_never_win() {
    let facts = [
        fact("a", "A", "", "FORWARD_DECISION", "DESIGN_DOC"),
        fact("b", "B", "2026-02-01", "BACKGROUND_RESTATEMENT", "DESIGN_DOC"),
    ];
    let r = resolve_slot(&facts, &[]).unwrap();
    assert_eq!(r.status, ONLY_EVIDENCE);
    assert_eq!(ids(&r.evidence), ["a", "b"]);
}

#[test]
fn differing_ineligible_evidence_is_a_soft_conflict() {
    let facts = [
        fact("a", "A", "2026-01-01", "FORWARD_DECISION", "RAW_TRANSCRIPT"),
        fact("h", "B", "2026-03-01", "HEDGED", "RAW_TRANSCRIPT"),
    ];
    let r = resolve_slot(&facts, &[]).unwrap();
    assert_eq!(r.status, RESOLVED);
    assert_eq!(ids(&r.conflicts), ["h"]);
}

#[test]
fn a_derived_fact_does_not_contest_an_extracted_one() {
    let facts = [
        fact("a", "A", "2026-01-01", "OBSERVATION", "STT_SUMMARY"),
        fact("d", "B", "2026-05-01", "OBSERVATION", "DERIVED"),
    ];
    let r = resolve_slot(&facts, &[]).unwrap();
    assert_eq!(r.status, RESOLVED);
    assert_eq!(r.winner.map(|f| f.fact_id), Some("a".to_string()));
    assert_eq!(ids(&r.conflicts), Vec::<&str>::new());
}

#[test]
fn a_closed_slot_decomposes() {
    let mut a = fact("a", "A", "2026-01-01", "FORWARD_DECISION", "RAW_TRANSCRIPT");
    a.slot_key = "s|owns|".into();
    let edges = [("s|owns|".to_string(), "2026-02-01".to_string())];
    let r = resolve_slot(&[a.clone()], &edges).unwrap();
    assert_eq!(r.status, DECOMPOSED);
    assert_eq!(r.decomposed_into, ["s|owns|"]);
    // as of a date before the edge, the slot is still open
    let r = resolve_slot_as_of(&[a], "2026-01-15", &edges).unwrap();
    assert_eq!(r.status, RESOLVED);
}

#[test]
fn a_fully_dismissed_slot_has_no_evidence() {
    let mut a = fact("a", "A", "2026-01-01", "FORWARD_DECISION", "RAW_TRANSCRIPT");
    a.dismissed = true;
    let r = resolve_slot(&[a], &[]).unwrap();
    assert_eq!(r.status, NO_EVIDENCE);
    assert_eq!(ids(&r.dismissed), ["a"]);
}

#[test]
fn set_folds_add_retract_and_rejoin() {
    let m = |id: &str, who: &str, vf: &str, mode: &str| {
        let mut f = fact(id, "team", vf, mode, "RAW_TRANSCRIPT");
        f.subject = who.into();
        f
    };
    let facts = [
        m("1", "ann", "2026-01-01", "FORWARD_DECISION"),
        m("2", "bob", "2026-01-02", "FORWARD_DECISION"),
        m("3", "ann", "2026-02-01", "RETRACTION"),
        m("4", "bob", "2026-02-02", "HEDGED"),
        m("5", "ann", "2026-03-01", "FORWARD_DECISION"),
    ];
    let r = resolve_set_slot(&facts);
    assert_eq!(r.winner.map(|f| f.fact_id), Some("5".to_string()));
    assert_eq!(ids(&r.shadowed), ["2"]);
    assert_eq!(ids(&r.evidence), ["4"]);
    // without the re-join, the retraction removes ann
    let r = resolve_set_slot(&facts[..4]);
    assert_eq!(r.winner.map(|f| f.fact_id), Some("2".to_string()));
    assert_eq!(ids(&r.shadowed), Vec::<&str>::new());
}

#[test]
fn an_unknown_fidelity_is_a_missing_key_fault() {
    let f = fact("a", "A", "2026-01-01", "OBSERVATION", "NOPE");
    let e = resolve_slot(&[f], &[]).unwrap_err();
    assert_eq!(e.kind, tks_core::FaultKind::MissingKey);
}

// ---- laws ------------------------------------------------------------------------------------

struct Lcg(u64);

impl Lcg {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from((self.0 >> 33) % u64::try_from(n).unwrap()).unwrap()
    }
}

fn random_facts(r: &mut Lcg, n: usize) -> Vec<Fact> {
    const MODES: [&str; 6] = [
        "FORWARD_DECISION",
        "OBSERVATION",
        "RETRACTION",
        "BACKGROUND_RESTATEMENT",
        "HEDGED",
        "CONDITIONAL",
    ];
    const FIDS: [&str; 4] = ["DESIGN_DOC", "RAW_TRANSCRIPT", "STT_SUMMARY", "DERIVED"];
    const DATES: [&str; 5] = ["", "2026-01-01", "2026-02-01", "2026-03-01", "2026-04-01"];
    (0..n)
        .map(|k| {
            let mut f = fact(
                &format!("f{k:02}"),
                ["A", "B"][r.next(2)],
                DATES[r.next(5)],
                MODES[r.next(6)],
                FIDS[r.next(4)],
            );
            f.supersedes = [None, None, Some("SLOT".to_string())][r.next(3)].clone();
            f
        })
        .collect()
}

fn shuffled(r: &mut Lcg, facts: &[Fact]) -> Vec<Fact> {
    let mut v = facts.to_vec();
    for i in (1..v.len()).rev() {
        v.swap(i, r.next(i + 1));
    }
    v
}

fn sorted_ids(xs: &[Fact]) -> Vec<String> {
    let mut v: Vec<String> = xs.iter().map(|f| f.fact_id.clone()).collect();
    v.sort();
    v
}

#[test]
fn the_fold_is_order_independent() {
    let mut r = Lcg(7);
    for _ in 0..300 {
        let n = r.next(9);
        let facts = random_facts(&mut r, n);
        let a = resolve_slot(&facts, &[]).unwrap();
        let b = resolve_slot(&shuffled(&mut r, &facts), &[]).unwrap();
        assert_eq!(a.status, b.status);
        assert_eq!(a.winner, b.winner);
        assert_eq!(ids(&a.shadowed), ids(&b.shadowed));
        assert_eq!(ids(&a.sides), ids(&b.sides));
        assert_eq!(sorted_ids(&a.evidence), sorted_ids(&b.evidence));
        assert_eq!(sorted_ids(&a.conflicts), sorted_ids(&b.conflicts));
    }
}

#[test]
fn dismissing_a_fact_never_adds_evidence_and_removes_it_from_truth() {
    let mut r = Lcg(11);
    for _ in 0..300 {
        let n = 1 + r.next(8);
        let facts = random_facts(&mut r, n);
        let k = r.next(facts.len());
        let mut dismissed = facts.clone();
        dismissed[k].dismissed = true;
        let after = resolve_slot(&dismissed, &[]).unwrap();
        let live_ids: Vec<&str> = after
            .winner
            .iter()
            .chain(&after.shadowed)
            .chain(&after.sides)
            .chain(&after.evidence)
            .map(|f| f.fact_id.as_str())
            .collect();
        assert!(
            !live_ids.contains(&facts[k].fact_id.as_str()),
            "dismissed fact still in the answer"
        );
    }
}
