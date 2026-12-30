//! Property tests of the as-of history (`facts.ask` with `as_of`): over generated histories of a recency-first slot (`status`,
//! `target_date`) stated on distinct dates in 2029-2031, the answer as of a date T is the value stated last on or before T, a
//! value stated after T is never shown among the values, and before the first statement there is no resolved answer. A small
//! deterministic generator (no external crate): 300 histories x 6 dates, both predicates, unrelated subjects added as noise.

use crate::ask::{AskArgs, answer_with_unconfirmed};
use crate::read::{Provenance, Retriever};
use serde_json::{Value, json};
use tks_store::{OpenMode, SqliteStore, Store};

struct Lcg(u64);
impl Lcg {
    fn next(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }
}

fn day(n: u64) -> String {
    // day n of 2029-01-01 .. 2031-12-31 (1095 days)
    let start = tks_dates::valid_date(2029, 1, 1).unwrap_or_else(|| unreachable!());
    let d = tks_dates::shift_days(start, i64::try_from(n).unwrap_or(0)).unwrap_or_else(|_| unreachable!());
    d.format("%Y-%m-%d").to_string()
}

fn fact(subject: &str, pred: &str, object: &str, from: &str, doc: &str) -> Value {
    json!({"subject": subject, "predicate": pred, "qualifiers": {}, "object": object, "object_entity_id": null,
        "valid_from": from, "valid_to": null, "observed_at": from, "ingested_at": "2031-12-31T00:00:00Z",
        "assertion_mode": "FORWARD_DECISION", "time_resolution": "EXPLICIT_DATE", "source_fidelity": "STT_SUMMARY",
        "source_doc": doc, "source_spans": [format!("{subject} {pred} {object}.")], "extractor_ver": "t@1",
        "supersedes": null, "date_basis": null, "date_confidence": null})
}

const STATUS: [&str; 5] = ["on track", "at risk", "blocked", "paused", "planned"];

#[test]
#[allow(clippy::many_single_char_names, clippy::too_many_lines)] // a generator, a store, a retriever, a date
fn class_as_of_answer_is_the_last_value_stated_on_or_before_the_date() {
    let mut g = Lcg(0x5eed_2030);
    for case in 0..300 {
        let s = SqliteStore::open(":memory:", OpenMode::ReadWrite, "2031-12-31T00:00:00Z")
            .unwrap_or_else(|_| unreachable!());
        let subject = format!("proj-{case}");
        s.add_entity(&subject, "Project", &format!("Project {case}"), &[])
            .unwrap_or_else(|_| unreachable!());
        s.add_entity("noise", "Project", "Noise", &[])
            .unwrap_or_else(|_| unreachable!());
        let pred = if case % 2 == 0 { "status" } else { "target_date" };
        let n = 1 + g.next(6);
        let mut days: Vec<u64> = Vec::new();
        while days.len() < usize::try_from(n).unwrap_or(1) {
            let d = g.next(1095);
            if !days.contains(&d) {
                days.push(d);
            }
        }
        let mut hist: Vec<(String, String)> = Vec::new();
        for (i, d) in days.iter().enumerate() {
            let obj = if pred == "status" {
                STATUS[usize::try_from(g.next(5)).unwrap_or(0)].to_string()
            } else {
                day(g.next(1095))
            };
            let from = day(*d);
            s.ingest_fact(&fact(&subject, pred, &obj, &from, &format!("d{case}-{i}.md")))
                .unwrap_or_else(|_| unreachable!());
            s.ingest_fact(&fact(
                "noise",
                pred,
                &obj,
                &day((*d + 7) % 1095),
                &format!("n{case}-{i}.md"),
            ))
            .unwrap_or_else(|_| unreachable!());
            hist.push((from, obj));
        }
        let prov = Provenance::default();
        let rt = Retriever::new(&s, None, &prov).unwrap_or_else(|_| unreachable!());
        for _ in 0..6 {
            let t = day(g.next(1095));
            let mut a = AskArgs::new(&subject, pred);
            a.as_of = Some(t.clone());
            let r = answer_with_unconfirmed(&rt, &a).unwrap_or_else(|_| unreachable!());
            let want = hist
                .iter()
                .filter(|(f, _)| *f <= t)
                .max_by(|x, y| x.0.cmp(&y.0))
                .map(|(_, o)| o.clone());
            match want {
                Some(w) => {
                    assert_eq!(
                        r["status"], "RESOLVED",
                        "case {case} {pred} as of {t}: {hist:?} -> {r}"
                    );
                    assert_eq!(
                        r["answer"].as_str(),
                        Some(w.as_str()),
                        "case {case} {pred} as of {t}: {hist:?}"
                    );
                }
                None => assert_ne!(
                    r["status"], "RESOLVED",
                    "case {case} {pred} as of {t} before {hist:?}: {r}"
                ),
            }
            for v in r["values"].as_array().into_iter().flatten() {
                if let Some(f) = v.get("valid_from").and_then(Value::as_str) {
                    assert!(f <= t.as_str(), "case {case}: a value stated {f} shown as of {t}");
                }
            }
        }
    }
}
