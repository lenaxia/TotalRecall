//! Class-level regression test of D35 (e2e E-AO-4): with `as_of`, the text recall reads from a document (the passages of its
//! best documents) is the document as it stood on that day: the newest revision stated on or before `as_of`, never a later one.
//! A fake read side serves the rows, the searches, a document's revisions and the text of each. Invented names, years 2029-2031.
#![allow(clippy::unwrap_used, clippy::panic, clippy::too_many_lines)] // a test fails by panicking
use super::*;

/// One document revision: number, anchor day, text.
type Rev = (i64, String, String);

#[derive(Default, Clone)]
struct Store {
    rows: Vec<Value>,
    revs: Vec<Rev>,
    /// a backend that lists no revisions (`documents.revisions` refused)
    no_revisions: bool,
}

impl Api for Store {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        let lim = usize::try_from(req.get("limit").and_then(Value::as_u64).unwrap_or(10)).unwrap();
        Ok(match op {
            "facts.search" => {
                let words: Vec<String> = toks(s(req, "text"))
                    .iter()
                    .filter(|w| !cues().stop.contains(*w))
                    .map(|w| stem(w))
                    .collect();
                let all = s(req, "match") == "all";
                let hits: Vec<&Value> = self
                    .rows
                    .iter()
                    .filter(|r| {
                        let rw = row_stems(r);
                        let hit = words.iter().filter(|w| rw.contains(*w)).count();
                        !words.is_empty() && if all { hit == words.len() } else { hit > 0 }
                    })
                    .take(lim)
                    .collect();
                json!({"total": hits.len(), "rows": hits})
            }
            "documents.revisions" if !self.no_revisions && s(req, "doc_id") == "d0" => {
                let cur = self.revs.iter().map(|r| r.0).max().unwrap_or(1);
                json!({"doc_id": "d0", "current_revision": cur,
                       "revisions": self.revs.iter().map(|r| json!({"revision": r.0, "anchor_date": r.1})).collect::<Vec<_>>()})
            }
            "documents.revisions" => {
                return Err(TksError::new(tks_core::ErrorCode::NotFound, "no revisions"));
            }
            "documents.get" if s(req, "doc_id") == "d0" => {
                let cur = self.revs.iter().map(|r| r.0).max().unwrap_or(1);
                let want = req.get("revision").and_then(Value::as_i64).unwrap_or(cur);
                let r = self.revs.iter().find(|r| r.0 == want).unwrap();
                let last = self.revs.iter().find(|r| r.0 == cur).unwrap();
                json!({"document": {"doc_id": "d0", "date": last.1, "title": "notes d0", "revision": cur}, "revision": want, "text": r.2})
            }
            "documents.get" => json!({"document": {}}),
            _ => json!({"rows": [], "values": [], "matches": [], "commitments": [], "asks": [], "items": []}),
        })
    }
}

const NAMES: [&str; 5] = ["Quillmoor", "Brantleigh", "Ostravel", "Toskane", "Wexmoor"];

/// The revisions of variant `v` (year `y`): rev 1 on 03-04 says the feed sweeps nightly; rev 2 on 03-07 adds that it sweeps hourly
/// since a queue leak; rev 3 on 03-13 that it sweeps every minute (a slip and a reason only later revisions hold).
fn store(v: usize, revs: usize, noise: usize) -> Store {
    let y = 2029 + v % 3;
    let n = NAMES[v];
    let mut st = Store::default();
    let head = "Intro paragraph about the team calendar and the offsite plans for spring.\n\n";
    let r1 = format!("{head}The {n} feed sweeps stale rows nightly when an upload fails.\n");
    let r2 = format!(
        "{r1}Update: the {n} feed now sweeps stale rows hourly when an upload fails, because of a queue leak.\n"
    );
    let r3 = format!("{r2}Update again: the {n} feed sweeps stale rows every minute when an upload fails.\n");
    for (k, (day, text)) in [("03-04", r1), ("03-07", r2), ("03-13", r3)]
        .into_iter()
        .enumerate()
        .take(revs)
    {
        st.revs
            .push((i64::try_from(k).unwrap() + 1, format!("{y}-{day}"), text));
    }
    st.rows.push(json!({"kind": "commitment", "id": "d0#0", "doc_id": "d0", "doc_date": format!("{y}-03-04"), "doc_title": "notes d0",
                        "text": format!("The {n} feed has an owner."), "quote": "", "status": "open", "record_kind": "action", "flags": []}));
    for k in 0..noise {
        st.rows.push(json!({"kind": "commitment", "id": format!("u{k}#0"), "doc_id": format!("u{k}"), "doc_date": format!("{y}-03-05"),
                            "doc_title": "lunch", "text": format!("Lunch order {k} for the Saltreed offsite."), "quote": "",
                            "status": "open", "record_kind": "action", "flags": []}));
    }
    st
}

fn passage_texts(p: &Value) -> Vec<String> {
    p["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
        .filter(|r| s(r, "kind") == "passage")
        .map(|r| s(&r, "claim").to_string())
        .collect()
}

/// `class_as_of_reads_the_revision_of_that_day`: five subjects, each with 0 / 5 / 30 unrelated documents, a document of three
/// revisions: with `as_of` on each revision's day, the day after and the day before the next, the passages hold what that revision
/// says and nothing a later one adds (`hourly`, `queue leak`, `every minute`). Near misses: no `as_of` reads the current revision (all
/// three statements may show); an `as_of` before the first revision reads no text of the document; a backend that lists no revisions
/// reads the current text as before; a document of one revision reads it for any `as_of` on or after its day.
#[test]
fn class_as_of_reads_the_revision_of_that_day() {
    let mut bad = Vec::new();
    let ask = |st: &Store, q: &str, as_of: Option<&str>| {
        let mut req = json!({"question": q});
        if let Some(d) = as_of {
            req["as_of"] = json!(d);
        }
        passage_texts(&recall(st, req.as_object().unwrap()).unwrap())
    };
    let later = ["hourly", "queue leak", "every minute"];
    for (v, n) in NAMES.iter().enumerate() {
        let y = 2029 + v % 3;
        let q = format!("How does the {n} feed sweep stale rows when an upload fails?");
        for noise in [0usize, 5, 30] {
            let st = store(v, 3, noise);
            // (as_of, the newest revision known then)
            for (d, rev) in [
                ("03-04", 1usize),
                ("03-05", 1),
                ("03-06", 1),
                ("03-07", 2),
                ("03-12", 2),
                ("03-13", 3),
                ("03-30", 3),
            ] {
                let t = ask(&st, &q, Some(&format!("{y}-{d}")));
                let shown = |w: &str| t.iter().any(|x| x.contains(w));
                if !shown("nightly") && rev == 1 {
                    bad.push(format!("v{v} +{noise} as_of {d}: rev 1 not read: {t:?}"));
                }
                let never: &[&str] = match rev {
                    1 => &later,
                    2 => &later[2..],
                    _ => &[],
                };
                if let Some(w) = never.iter().find(|w| shown(w)) {
                    bad.push(format!(
                        "v{v} +{noise} as_of {d}: later revision's `{w}` shown: {t:?}"
                    ));
                }
                if rev == 2 && !shown("hourly") {
                    bad.push(format!("v{v} +{noise} as_of {d}: rev 2 not read: {t:?}"));
                }
                if rev == 3 && !shown("every minute") {
                    bad.push(format!("v{v} +{noise} as_of {d}: rev 3 not read: {t:?}"));
                }
            }
            // near miss: no as_of reads the current revision
            let t = ask(&st, &q, None);
            if !t.iter().any(|x| x.contains("every minute")) {
                bad.push(format!("v{v} +{noise} no as_of: {t:?}"));
            }
            // near miss: before the first revision, no text of the document
            let t = ask(&st, &q, Some(&format!("{y}-03-01")));
            if !t.is_empty() {
                bad.push(format!("v{v} +{noise} before rev 1: {t:?}"));
            }
            // near miss: a backend with no revision list reads the current text
            let mut nr = st.clone();
            nr.no_revisions = true;
            let t = ask(&nr, &q, Some(&format!("{y}-03-05")));
            if !t.iter().any(|x| x.contains("every minute")) {
                bad.push(format!("v{v} +{noise} no revisions: {t:?}"));
            }
            // near miss: one revision only
            let one = store(v, 1, noise);
            let t = ask(&one, &q, Some(&format!("{y}-03-20")));
            if !t.iter().any(|x| x.contains("nightly")) {
                bad.push(format!("v{v} +{noise} one revision: {t:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
