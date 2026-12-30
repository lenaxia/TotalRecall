//! Class-level regression test of NS-1's page side (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; blind audit #10 W10N-03 /
//! W10N-19, a ticket's old blocked state answered as current while a newer document on the same named object says otherwise). A fake
//! read side answers `recall.newer` from a table, so the test pins what the page does with a newer state: the blocked row shows the
//! newest other document's rows on its object as `later` rows marked `relation: newer`, the text says `newer state:`, and no direct
//! row moves (the newer rows are not counted in the page's byte limit). The store side has its own class test
//! (`tests/class_ns_store.rs`). Invented names, years 2029-2031.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::too_many_lines
)] // a test fails by panicking; generated rows
use super::*;

#[derive(Default, Clone)]
struct Store {
    rows: Vec<Value>,
    /// (open row id, candidate rows the store answers for it)
    newer: Vec<(String, Vec<Value>)>,
    /// the subject `recall.newer` names, and the word keys it reports as the store's common vocabulary (NS-3)
    subject: String,
    generic: Vec<String>,
}

impl Store {
    fn add(&mut self, doc: &str, date: &str, kind: &str, status: &str, texts: &[String]) {
        for t in texts {
            let i = self.rows.iter().filter(|r| s(r, "doc_id") == doc).count();
            self.rows.push(json!({"kind": "commitment", "id": format!("{doc}#{i}"), "doc_id": doc, "doc_date": date,
                                  "doc_title": format!("notes {doc}"), "text": t, "quote": "", "status": status,
                                  "record_kind": kind, "flags": []}));
        }
    }
}

impl Api for Store {
    fn call(&self, op: &str, req: &Value) -> Result<Value, TksError> {
        let lim = req.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
        Ok(match op {
            "facts.search" => {
                let words: Vec<String> = toks(s(req, "text"))
                    .iter()
                    .filter(|w| !cues().stop.contains(*w))
                    .map(|w| stem(w))
                    .collect();
                let all = s(req, "match") == "all";
                let doc = req
                    .get("doc")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(Value::as_str);
                let mut hits: Vec<(usize, &Value)> = self
                    .rows
                    .iter()
                    .map(|r| {
                        let rw = row_stems(r);
                        (words.iter().filter(|w| rw.contains(*w)).count(), r)
                    })
                    .filter(|(hit, r)| {
                        !words.is_empty()
                            && (if all { *hit == words.len() } else { *hit > 0 })
                            && doc.is_none_or(|d| d == s(r, "doc_id"))
                    })
                    .collect();
                hits.sort_by_key(|h| std::cmp::Reverse(h.0));
                let n = hits.len();
                json!({"total": n, "rows": hits.into_iter().take(lim).map(|(_, r)| r.clone()).collect::<Vec<_>>()})
            }
            newer::NEWER_OP => {
                let ids: Vec<&str> = req["ids"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(Value::as_str)
                    .collect();
                let out: Vec<Value> = self
                    .newer
                    .iter()
                    .filter(|(id, _)| ids.contains(&id.as_str()))
                    .map(|(id, c)| json!({"id": id, "subject": self.subject, "candidates": c}))
                    .collect();
                json!({"rows": out, "generic": self.generic, "generic_codes": []})
            }
            _ => json!({"rows": [], "values": [], "matches": [], "commitments": [], "asks": [], "items": []}),
        })
    }
}

fn ask(st: &dyn Api, q: &str) -> Value {
    recall(st, &json!({"question": q}).as_object().cloned().unwrap()).unwrap()
}

/// (row id, the ids of its newer-state rows) of every row of a page, in page order
fn page_rows(p: &Value) -> Vec<(String, Vec<String>)> {
    p["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
        .map(|r| {
            let n: Vec<String> = r["later"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|l| s(l, "relation") == newer::RELATION)
                .map(|l| s(l, "id").to_string())
                .collect();
            (s(&r, "id").to_string(), n)
        })
        .collect()
}

const SYL: [&str; 12] = [
    "ka", "ro", "mi", "tel", "vu", "san", "dor", "pi", "lex", "qua", "zen", "bo",
];

/// Seven invented words of their own for row `n` (no two generated rows are near-duplicates).
fn words(n: usize) -> String {
    (0..7)
        .map(|k| {
            let x = n * 7 + k;
            format!("{}{}{}", SYL[x % 12], SYL[(x / 12) % 12], SYL[(x / 144) % 12])
        })
        .collect::<Vec<_>>()
        .join(" ")
}

const OBJECTS: [&str; 6] = [
    "QuillmoorIngestService",
    "Pipeline:7702394",
    "qb-west-9-ledger-sync",
    "BrantleighRelay2",
    "gamma-kx-dataplane",
    "OstravelQueueWorker",
];

/// Variant `v` with `filler` other matching documents and `noise` unrelated rows: the blocked row in a ticket / mail / chat, its
/// candidates (a chat triage / mail / ticket newer state). Returns the store with the candidates, the store without, the question,
/// the blocked row's id and the newer row's id.
fn case(v: usize, filler: usize, noise: usize) -> (Store, Store, String, String, String) {
    let year = 2029 + v % 3;
    let date = |d: usize| format!("{year}-0{}-{:02}", 2 + v % 7, 3 + d);
    let obj = OBJECTS[v];
    let kinds = ["ticket", "mail", "chat"];
    let a = format!("{}{v}a", &kinds[v % 3][..1]);
    let mut st = Store::default();
    st.add(
        &a,
        &date(0),
        "blocker",
        "blocked",
        &[format!(
            "The {obj} promotion to every stage is blocked by the failed rollout ({v})."
        )],
    );
    st.add(
        &a,
        &date(0),
        "action",
        "open",
        &[format!("Retry the {obj} rollout once the stack is fixed.")],
    );
    let tail = if filler > 20 {
        " The notes list each retry window, each host group and each operator step taken.".repeat(20)
    } else {
        String::new()
    };
    for f in 0..filler {
        st.add(
            &format!("{a}f{f}"),
            &date(1),
            "event",
            "done",
            &[format!("The {obj} rollout: {}.{tail}", words(v * 100 + f))],
        );
    }
    for n in 0..noise {
        st.add(
            &format!("{a}n{n}"),
            &date(1),
            "event",
            "done",
            &[format!("Lunch order {n} for the Saltreed offsite.")],
        );
    }
    let plain = st.clone();
    let b = format!("{}{v}b", &kinds[(v + 1) % 3][..1]);
    let newer_id = format!("{b}#0");
    let cands = vec![
        json!({"kind": "commitment", "id": newer_id, "doc_id": b, "doc_date": date(9), "date": date(9),
                            "text": format!("All {obj} promotions promoted with no failures; the block cleared."), "quote": "",
                            "status": "done", "record_kind": "event", "flags": [], "relation": newer::RELATION}),
    ];
    st.newer.push((format!("{a}#0"), cands));
    (
        st,
        plain,
        format!("Why is the {obj} rollout stuck?"),
        format!("{a}#0"),
        newer_id,
    )
}

/// `class_newer_state_follows_the_blocked_row`: six objects (a CamelCase service, a `Pipeline:N` id, a hyphenated stage, letters and
/// digits), the blocked row in a ticket, a mail or a chat document and the newer state in another kind, each with 0 / 5 / 30 other
/// matching documents and 0 / 30 unrelated rows (30 gives a second page). The blocked row carries the newer row as `later`, marked
/// `relation: newer`; the text block says `newer state:` and `[newer state in ...]`; every direct row of the page without the newer
/// state is on the page (a row with a `later` is listed first in its group), and page 2 holds the same rows. Near misses: a candidate already a direct row of the page is not
/// repeated; an open action (not a blocker) gets no newer state; the store answering nothing leaves the page byte-identical.
#[test]
fn class_newer_state_follows_the_blocked_row() {
    let mut bad = Vec::new();
    for v in 0..6usize {
        for (filler, noise) in [(0usize, 0usize), (5, 0), (5, 30), (30, 30)] {
            let (st, plain, q, a, n) = case(v, filler, noise);
            let page = ask(&st, &q);
            let with = page_rows(&page);
            let without = page_rows(&ask(&plain, &q));
            match with.iter().find(|r| r.0 == a) {
                Some(r) if r.1 == vec![n.clone()] => {}
                other => bad.push(format!("v{v} f{filler} n{noise}: blocked row {other:?}")),
            }
            if with.iter().any(|r| r.0 != a && !r.1.is_empty()) {
                bad.push(format!(
                    "v{v} f{filler} n{noise}: a newer state on another row {with:?}"
                ));
            }
            // the same rows on the page (a row with a `later` is listed first in its document's group, as before NS-1)
            let ids = |x: &[(String, Vec<String>)]| {
                let mut v = x.iter().map(|r| r.0.clone()).collect::<Vec<_>>();
                v.sort();
                v
            };
            if ids(&with) != ids(&without) {
                bad.push(format!(
                    "v{v} f{filler} n{noise}: direct rows moved {:?} vs {:?}",
                    ids(&with),
                    ids(&without)
                ));
            }
            let text = page::render(&page);
            if !text.contains("    newer state: ") || !text.contains("[newer state in ") {
                bad.push(format!("v{v} f{filler} n{noise}: text block {text}"));
            }
            let second = |st: &Store| {
                ask(st, &q)["page"]["next_cursor"].as_str().map(|c| {
                    page_rows(
                        &recall(
                            st,
                            &json!({"question": q, "cursor": c}).as_object().cloned().unwrap(),
                        )
                        .unwrap(),
                    )
                })
            };
            if second(&st).map(|p| ids(&p)) != second(&plain).map(|p| ids(&p)) {
                bad.push(format!("v{v} f{filler} n{noise}: page 2 moved"));
            }
            if filler == 30 && second(&plain).is_none() {
                bad.push(format!("v{v}: the large variant has no second page"));
            }
            // near miss: the store's candidate is the page's own action row: not repeated, no newer state
            let mut own = plain.clone();
            let act = format!("{}#1", a.trim_end_matches("#0"));
            let row = own.rows.iter().find(|r| s(r, "id") == act).cloned().unwrap();
            own.newer.push((a.clone(), vec![row]));
            if ask(&own, &q) != ask(&plain, &q) {
                bad.push(format!(
                    "v{v} f{filler} n{noise}: a row of the page was repeated as a newer state"
                ));
            }
            // near miss: the open action is asked about, not the blocker: nothing for it
            let mut act_st = plain.clone();
            act_st.newer.push((act.clone(), st.newer[0].1.clone()));
            if ask(&act_st, &q) != ask(&plain, &q) {
                bad.push(format!(
                    "v{v} f{filler} n{noise}: an open action got a newer state"
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `class_newer_state_pick`: the newest other document that shares a word with the blocked row gives the rows, those that show the
/// blocked row's issue first, then the most shared words; a newer document that shares no word or only the subject's own words gives none, and when the
/// newest state is already on the page nothing older is shown. Six surfaces, invented names.
#[test]
fn class_newer_state_pick() {
    let mut bad = Vec::new();
    for (v, obj) in OBJECTS.iter().enumerate() {
        let year = 2029 + v % 3;
        let open = json!({"text": format!("The {obj} deploy to the north stage is blocked."), "quote": ""});
        let row = |id: &str, doc: &str, day: u32, text: String| json!({"id": id, "doc_id": doc, "date": format!("{year}-05-{day:02}"), "text": text, "quote": ""});
        // candidates come newest first
        let cands = vec![
            row("n0", "d9", 20, format!("Lunch for the {obj} team.")),
            row(
                "n1",
                "d8",
                18,
                format!("The {obj} deploys finished on every stage."),
            ),
            row("n2", "d8", 18, format!("The {obj} north stage is green.")),
            row(
                "n3",
                "d7",
                12,
                format!("The {obj} deploy to the north stage failed again."),
            ),
        ];
        let got: Vec<String> = newer::pick(&open, obj, "", &cands, &[], &newer::Generic::default())
            .iter()
            .map(|r| s(r, "id").to_string())
            .collect();
        if got.len() != 2 || got.iter().any(|g| g != "n1" && g != "n2") {
            bad.push(format!("v{v}: {got:?}"));
        }
        // the newest sharing document's rows are on the page: nothing older is shown instead
        let on = ["n1", "n2"];
        let got: Vec<String> = newer::pick(&open, obj, "", &cands, &on, &newer::Generic::default())
            .iter()
            .map(|r| s(r, "id").to_string())
            .collect();
        if !got.is_empty() {
            bad.push(format!("v{v} on page: {got:?}"));
        }
        // near miss: only the subject's own words in common
        let only = vec![row("m0", "d9", 20, format!("{obj} {obj}."))];
        if !newer::pick(&open, obj, "", &only, &[], &newer::Generic::default()).is_empty() {
            bad.push(format!("v{v}: the subject alone linked"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Invented stage / region / target surfaces (each names a code: a token of letters and digits, or a 3-letter part of a hyphenated
/// token), and for each a different one of the same shape.
const STAGES: [&str; 6] = [
    "gamma-wave-7",
    "prod-qxv",
    "onebox-zrb",
    "beta-kel-2",
    "prod-wyn-dataplane",
    "preprod-vto",
];
const OTHERS: [&str; 6] = [
    "gamma-wave-8",
    "prod-qxw",
    "onebox-zrc",
    "beta-kem-3",
    "prod-wym-dataplane",
    "preprod-vtp",
];

/// A candidate row of `recall.newer` (newest first in a list): id, document (chat / mail / ticket by `n`), day, kind, status, text.
fn cand(id: &str, n: usize, day: &str, kind: &str, status: &str, text: &str) -> Value {
    let doc = format!("{}-{n}", ["chat", "mail", "ticket"][n % 3]);
    json!({"kind": "commitment", "id": id, "doc_id": doc, "doc_date": day, "date": day, "text": text, "quote": "",
           "status": status, "record_kind": kind, "flags": [], "relation": newer::RELATION})
}

/// `noise` unrelated candidates (newer than everything, sharing no word with the open row), then `rows`.
fn with_noise(noise: usize, year: usize, rows: Vec<Value>) -> Vec<Value> {
    let mut v: Vec<Value> = (0..noise)
        .map(|k| {
            cand(
                &format!("z{k}"),
                k,
                &format!("{year}-11-30"),
                "event",
                "done",
                &format!("Lunch order {k} for the Saltreed offsite."),
            )
        })
        .collect();
    v.extend(rows);
    v
}

fn picked(
    open: &Value,
    obj: &str,
    day: &str,
    cands: &[Value],
    generic: &newer::Generic,
) -> Vec<(String, String)> {
    newer::pick(open, obj, day, cands, &[], generic)
        .iter()
        .map(|r| (s(r, "id").to_string(), s(r, "relation").to_string()))
        .collect()
}

/// `class_newer_state_not_later` (NS-2, ns1-guard): a row stated after the blocked row that RECOUNTS the past is not its newer
/// state. Six objects, six stages, years 2029-2031, chat / mail / ticket documents, 0 / 5 / 30 unrelated candidates. Dropped: every
/// `on` / `in` date before the blocked row's day (ISO, `in 3 - 4/<year>`, a year-less `on May-03`, `on 3 May <year>`), a row that
/// tells what set the state off (`was triggered by`, `triggering`, `was caused by`). Near misses that still attach: `since <past
/// date>`, `last run <past day>`, `superseded the <past date> rollback` (reference points), `on <later date>`, no date, and a past
/// and a later `on` date together.
#[test]
fn class_newer_state_not_later() {
    let mut bad = Vec::new();
    for (v, obj) in OBJECTS.iter().enumerate() {
        let year = 2029 + v % 3;
        let st = STAGES[v];
        let day = format!("{year}-05-14");
        let open = json!({"text": format!("The {obj} rollout to {st} is blocked by the failed canary."), "quote": ""});
        let gone = [
            format!("The {obj} canary rollout was deployed to {st} on {year}-05-02."),
            format!("The {obj} canary rollout to {st} was blocked in 3 - 4/{year}."),
            format!("The {obj} canary rollout to {st} failed on May-03."),
            format!("The {obj} canary rollout to {st} failed on 3 May {year}."),
            format!("The canary rollout to {st} was triggered by a stale {obj} alarm."),
            format!("The canary failed on {st}, triggering a rollback of {obj}."),
            format!("The {st} canary rollout was caused by a {obj} config push."),
        ];
        let kept = [
            format!("The {obj} canary rollout to {st} is still blocked since {year}-05-02."),
            format!("The {obj} canary rollout to {st}: last run May-01, still failing."),
            format!("The {obj} canary rollout to {st} superseded the {year}-05-02 rollback."),
            format!("The {obj} canary rollout to {st} was deployed on {year}-05-20."),
            format!("The {obj} canary rollout to {st} cleared."),
            format!("The {obj} canary rollout to {st} failed on {year}-05-02 and cleared on {year}-05-19."),
        ];
        for noise in [0usize, 5, 30] {
            for (i, t) in gone.iter().enumerate() {
                let c = with_noise(
                    noise,
                    year,
                    vec![cand("x", v + i, &format!("{year}-05-21"), "event", "done", t)],
                );
                let got = picked(&open, obj, &day, &c, &newer::Generic::default());
                if !got.is_empty() {
                    bad.push(format!("v{v} n{noise} recount {i} attached: {got:?}"));
                }
            }
            for (i, t) in kept.iter().enumerate() {
                let c = with_noise(
                    noise,
                    year,
                    vec![cand("k", v + i, &format!("{year}-05-21"), "event", "done", t)],
                );
                let got = picked(&open, obj, &day, &c, &newer::Generic::default());
                if got != vec![("k".to_string(), newer::RELATION.to_string())] {
                    bad.push(format!("v{v} n{noise} near miss {i} not attached: {got:?}"));
                }
            }
            // the restatement is newest: the older real newer state of another document is shown instead
            let c = with_noise(
                noise,
                year,
                vec![
                    cand("x", v, &format!("{year}-05-22"), "event", "done", &gone[v]),
                    cand("k", v + 1, &format!("{year}-05-18"), "event", "done", &kept[4]),
                ],
            );
            let got = picked(&open, obj, &day, &c, &newer::Generic::default());
            if got != vec![("k".to_string(), newer::RELATION.to_string())] {
                bad.push(format!("v{v} n{noise} next in line: {got:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `class_newer_state_year_less_date_across_year_end` (debt7-fix NS-YR): a year-less `on` date of a candidate row is read as its
/// nearest past occurrence from the candidate's OWN day, not with the blocked row's year. Six objects, six stages, years 2029-2031,
/// chat / mail / ticket, `on Dec-30` and `on 30 Dec` forms, 0 / 5 / 30 unrelated candidates. Dropped: a January row recounting a
/// December failure before a January blocked row. Kept (the newer state): a January row's `on Jan-02` after a December blocked row,
/// a January row recounting a December day after a December blocked row, a January row naming a coming `on Feb-10`. Near misses with
/// no year end in between stay as they were: a same-year recount before the blocked day is dropped, a later same-year date is kept.
#[test]
fn class_newer_state_year_less_date_across_year_end() {
    let mut bad = Vec::new();
    for (v, obj) in OBJECTS.iter().enumerate() {
        let year = 2029 + v % 3;
        let next = year + 1;
        let st = STAGES[v];
        let open = json!({"text": format!("The {obj} rollout to {st} is blocked by the failed canary."), "quote": ""});
        // (blocked day, candidate day, candidate text, dropped)
        let rows = [
            (
                format!("{next}-01-04"),
                format!("{next}-01-09"),
                format!("The {obj} canary rollout to {st} failed on Dec-30."),
                true,
            ),
            (
                format!("{next}-01-04"),
                format!("{next}-01-09"),
                format!("The {obj} canary rollout to {st} failed on 30 Dec."),
                true,
            ),
            (
                format!("{year}-12-28"),
                format!("{next}-01-05"),
                format!("The {obj} canary rollout to {st} was deployed on Jan-02."),
                false,
            ),
            (
                format!("{year}-12-28"),
                format!("{next}-01-05"),
                format!("The {obj} canary rollout to {st} was deployed on 2 January."),
                false,
            ),
            (
                format!("{year}-12-27"),
                format!("{next}-01-06"),
                format!("The {obj} canary rollout to {st} cleared on Dec-30."),
                false,
            ),
            (
                format!("{year}-12-28"),
                format!("{next}-01-05"),
                format!("The {obj} canary rollout to {st} is planned on Feb-10."),
                false,
            ),
            // near misses: no year end between the two days
            (
                format!("{year}-05-14"),
                format!("{year}-05-21"),
                format!("The {obj} canary rollout to {st} failed on May-03."),
                true,
            ),
            (
                format!("{year}-05-14"),
                format!("{year}-05-21"),
                format!("The {obj} canary rollout to {st} cleared on May-19."),
                false,
            ),
        ];
        for noise in [0usize, 5, 30] {
            for (i, (day, own, t, dropped)) in rows.iter().enumerate() {
                let c = with_noise(noise, year, vec![cand("k", v + i, own, "event", "done", t)]);
                let got = picked(&open, obj, day, &c, &newer::Generic::default());
                let want: Vec<(String, String)> = if *dropped {
                    vec![]
                } else {
                    vec![("k".to_string(), newer::RELATION.to_string())]
                };
                if got != want {
                    bad.push(format!("v{v} n{noise} row {i} ({t} on {own} vs {day}): {got:?}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `class_newer_state_same_issue` (NS-3, ns1-guard): a row on the same object but about a different issue is not the blocked row's
/// newer state. Six objects, six coded stages and six other stages of the same shape, chat / mail / ticket, 0 / 5 / 30 unrelated
/// candidates. With a code in the blocked row: a done row on the same stage is shown, one on another stage or with no code is not, a
/// blocker that does not name the stage is not, a blocker on the stage is shown, an open event on another stage is not. Without a
/// code: a done row sharing only the store's common words is kept as a later row (NS-4), one that also names its own code is not, one
/// sharing an uncommon word is shown. A code the store holds in common does not count as the blocked row's code.
#[test]
fn class_newer_state_same_issue() {
    let mut bad = Vec::new();
    let n = newer::RELATION.to_string();
    let l = newer::LATER_ON.to_string();
    for (v, obj) in OBJECTS.iter().enumerate() {
        let year = 2029 + v % 3;
        let (st, ot) = (STAGES[v], OTHERS[v]);
        let day = format!("{year}-05-14");
        let later = format!("{year}-05-21");
        let open = json!({"text": format!("The {obj} rollout to {st} is blocked by the failed canary."), "quote": ""});
        let cases: [(&str, &str, String, Option<&String>); 7] = [
            (
                "event",
                "done",
                format!("The {obj} canary rollout to {st} succeeded."),
                Some(&n),
            ),
            (
                "event",
                "done",
                format!("The {obj} canary rollout to {ot} succeeded."),
                None,
            ),
            (
                "event",
                "done",
                format!("The {obj} canary rollout succeeded everywhere."),
                None,
            ),
            (
                "blocker",
                "blocked",
                format!("The {obj} canary rollout is held by four disables."),
                None,
            ),
            (
                "blocker",
                "blocked",
                format!("The {obj} rollout to {st} is still blocked by the canary."),
                Some(&n),
            ),
            (
                "event",
                "open",
                format!("The {obj} canary rollout is waiting only on windows and approvals."),
                Some(&l),
            ),
            (
                "event",
                "open",
                format!("The {obj} canary rollout to {ot} is waiting."),
                None,
            ),
        ];
        let open2 = json!({"text": format!("The {obj} merge is stuck on the failed canary."), "quote": ""});
        let common = newer::Generic {
            words: ["merge".to_string()].into_iter().collect(),
            codes: std::collections::HashSet::new(),
        };
        let cases2: [(String, &newer::Generic, Option<&String>); 3] = [
            (format!("The {obj} merge window passed."), &common, Some(&l)),
            (format!("The {obj} merge to {ot} passed."), &common, None),
            (
                format!("The {obj} merge window passed."),
                &newer::Generic::default(),
                Some(&n),
            ),
        ];
        // a code the store holds in common: the blocked row names no code of its own, an uncommon shared word shows the issue
        let st_key: String = newer::codes(st, "")
            .iter()
            .map(|c| super::stem(c).chars().take(6).collect::<String>())
            .collect::<Vec<_>>()
            .join(" ");
        let common_code = newer::Generic {
            words: std::collections::HashSet::new(),
            codes: st_key.split(' ').map(str::to_string).collect(),
        };
        for noise in [0usize, 5, 30] {
            for (i, (kind, status, t, want)) in cases.iter().enumerate() {
                let c = with_noise(noise, year, vec![cand("c", v + i, &later, kind, status, t)]);
                let got = picked(&open, obj, &day, &c, &newer::Generic::default());
                let want: Vec<(String, String)> =
                    want.iter().map(|w| ("c".to_string(), (*w).clone())).collect();
                if got != want {
                    bad.push(format!("v{v} n{noise} case {i} ({t}): {got:?}"));
                }
            }
            for (i, (t, g, want)) in cases2.iter().enumerate() {
                let c = with_noise(noise, year, vec![cand("c", v + i, &later, "event", "done", t)]);
                let got = picked(&open2, obj, &day, &c, g);
                let want: Vec<(String, String)> =
                    want.iter().map(|w| ("c".to_string(), (*w).clone())).collect();
                if got != want {
                    bad.push(format!("v{v} n{noise} no-code case {i} ({t}): {got:?}"));
                }
            }
            let c = with_noise(
                noise,
                year,
                vec![cand(
                    "c",
                    v,
                    &later,
                    "event",
                    "done",
                    &format!("The {obj} rollout succeeded."),
                )],
            );
            let got = picked(&open, obj, &day, &c, &common_code);
            if got != vec![("c".to_string(), n.clone())] {
                bad.push(format!("v{v} n{noise} common code: {got:?}"));
            }
            // the issue's row is shown first, the later row on the object second, from the same newest document
            let c = with_noise(
                noise,
                year,
                vec![
                    cand("w", 9, &later, "event", "open", &cases[5].2),
                    cand("s", 9, &later, "event", "done", &cases[0].2),
                ],
            );
            let got = picked(&open, obj, &day, &c, &newer::Generic::default());
            if got != vec![("s".to_string(), n.clone()), ("w".to_string(), l.clone())] {
                bad.push(format!("v{v} n{noise} order: {got:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `class_newer_state_label` (NS-4, ns1-guard): a later row on the blocked row's object that does not show its issue is not
/// labelled as a newer state: the page carries it as `relation: later_on` with `object`, the text says `later on <object>: ` and
/// `[later on <object> in <doc> <date>]`, never `newer state`; a row that shows the issue keeps `newer state:`. Six objects, ticket /
/// mail / chat, 0 / 5 / 30 matching documents and 0 / 30 unrelated rows; the direct rows of the page do not move.
#[test]
fn class_newer_state_label() {
    let mut bad = Vec::new();
    for (v, obj) in OBJECTS.iter().enumerate() {
        for (filler, noise) in [(0usize, 0usize), (5, 0), (30, 30)] {
            let (mut st, plain, q, a, n) = case(v, filler, noise);
            // the store's common vocabulary holds every word the newer row shares with the blocked row
            st.subject = obj.to_lowercase();
            let shared: Vec<String> = ["promot", "block", "rollou", "failed", "fail"]
                .iter()
                .map(|x| (*x).to_string())
                .collect();
            st.generic = shared.clone();
            st.newer[0].1[0]["status"] = json!("open");
            let page = ask(&st, &q);
            let rel: Vec<(String, String, String)> = page["groups"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
                .flat_map(|r| {
                    r["later"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .map(move |l| (s(&r, "id").to_string(), l))
                })
                .map(|(id, l)| (id, s(&l, "relation").to_string(), s(&l, "id").to_string()))
                .filter(|(_, rel, _)| rel == newer::RELATION || rel == newer::LATER_ON)
                .collect();
            if rel != vec![(a.clone(), newer::LATER_ON.to_string(), n.clone())] {
                bad.push(format!("v{v} f{filler} n{noise}: later rows {rel:?}"));
            }
            // the page's text without the hint (HINT-NS: the hint names both markers)
            let text = page::render(&page).replace(super::HINT, "");
            let label = format!("    later on {}: ", obj.to_lowercase());
            if !text.contains(&label)
                || !text.contains(&format!("[later on {} in ", obj.to_lowercase()))
                || text.contains("newer state")
            {
                bad.push(format!("v{v} f{filler} n{noise}: text block {text}"));
            }
            let ids = |p: &Value| {
                let mut x: Vec<String> = page_rows(p).into_iter().map(|r| r.0).collect();
                x.sort();
                x
            };
            if ids(&page) != ids(&ask(&plain, &q)) {
                bad.push(format!("v{v} f{filler} n{noise}: direct rows moved"));
            }
            // near miss: the shared word is not common: a newer state, labelled so
            st.generic.clear();
            let text = page::render(&ask(&st, &q)).replace(super::HINT, "");
            if !text.contains("    newer state: ") || text.contains("later on ") {
                bad.push(format!(
                    "v{v} f{filler} n{noise}: uncommon word not a newer state {text}"
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// debt7-fix HINT-NS: the page hint names NS-1's markers (`[newer state in ...]` with the newer rows, `later on <object>` as other news
/// of the object). hint-b SIF-3 (replaces debt8-fix HINT-98's base hint), class `class_hint_budget_counts_the_hint`: the page budget
/// ([`super::page`]) adds the whole hint, so the hint's bytes take the place of rows and a shorter hint leaves room for them.
#[test]
fn class_hint_budget_counts_the_hint() {
    assert_eq!(super::HINT_COUNTED, super::HINT.len());
    assert!(super::HINT.contains("[newer state in ...]"));
    assert!(super::HINT.contains("`later on <object>` = other news of that object"));
    // debt10-fix OI-1: the hint of a page with an `other item:` line names it, in the marker list, and is the base hint otherwise
    assert!(!super::HINT.contains("other item"));
    assert_eq!(
        super::HINT_OTHER_ITEM,
        super::HINT.replacen(
            "other news of that object)",
            "other news of that object; `other item:` = another item's row)",
            1
        )
    );
    // AQ-2's step stays in the hint
    assert!(
        super::HINT.contains("A part of the question no row answers: call tks_recall with that part alone.")
    );
    // the page budget: an empty page costs the head, the footer, the WHOLE hint and its empty parts (any other count fails)
    assert_eq!(super::page::empty_page_hint_bytes(), super::HINT.len());
}

/// `class_newer_state_recounts_an_earlier_action` (ns-resid NS-6): a later document's row that tells about an EARLIER action (`the
/// earlier log review found ...`) recounts what happened before the blocked row's newer state, so it is not one. Six objects, six
/// stages, years 2029-2031, chat / mail / ticket documents, 0 / 5 / 30 unrelated candidates. Dropped: six determiner + `earlier`
/// forms (`the`, `an`, `that`, `its`, `their`, `this`). Near misses that still attach: `earlier than`, the adverb (`earlier this
/// week`), an earlier event that is `now` resolved, `finished earlier than planned`, a plain newer state, `no earlier than`; and when
/// the recount is the newest row, the older real newer state of another document is shown instead.
#[test]
fn class_newer_state_recounts_an_earlier_action() {
    let mut bad = Vec::new();
    for (v, obj) in OBJECTS.iter().enumerate() {
        let year = 2029 + v % 3;
        let st = STAGES[v];
        let day = format!("{year}-05-14");
        let open = json!({"text": format!("The {obj} rollout to {st} is blocked by the failed canary."), "quote": ""});
        let gone = [
            format!("The earlier {obj} canary log review found 40 timeouts per hour on {st}."),
            format!("An earlier {obj} canary attempt on {st} failed on the same alarm."),
            format!("That earlier {obj} canary rollout to {st} was rolled back by its alarm."),
            format!("Its earlier canary dry run against {st} reported 12 missing {obj} rows."),
            format!("Their earlier {obj} audit of {st} showed the canary failing."),
            format!("This earlier {obj} rollback of {st} left the canary in alarm."),
        ];
        let kept = [
            format!("The {obj} canary rollout to {st} cannot finish earlier than the next window."),
            format!("Earlier this week the {obj} canary rollout to {st} cleared."),
            format!("The earlier {obj} canary failure on {st} is now resolved."),
            format!("The {obj} canary rollout to {st} finished earlier than planned."),
            format!("The {obj} canary rollout to {st} cleared."),
            format!("The {obj} canary rollout to {st} can resume no earlier than Friday."),
        ];
        for noise in [0usize, 5, 30] {
            for (i, t) in gone.iter().enumerate() {
                let c = with_noise(
                    noise,
                    year,
                    vec![cand("x", v + i, &format!("{year}-05-21"), "event", "done", t)],
                );
                let got = picked(&open, obj, &day, &c, &newer::Generic::default());
                if !got.is_empty() {
                    bad.push(format!("v{v} n{noise} earlier recount {i} attached: {got:?}"));
                }
            }
            for (i, t) in kept.iter().enumerate() {
                let c = with_noise(
                    noise,
                    year,
                    vec![cand("k", v + i, &format!("{year}-05-21"), "event", "done", t)],
                );
                let got = picked(&open, obj, &day, &c, &newer::Generic::default());
                if got != vec![("k".to_string(), newer::RELATION.to_string())] {
                    bad.push(format!("v{v} n{noise} near miss {i} not attached: {got:?}"));
                }
            }
            let c = with_noise(
                noise,
                year,
                vec![
                    cand("x", v, &format!("{year}-05-22"), "event", "done", &gone[v]),
                    cand("k", v + 1, &format!("{year}-05-18"), "event", "done", &kept[4]),
                ],
            );
            let got = picked(&open, obj, &day, &c, &newer::Generic::default());
            if got != vec![("k".to_string(), newer::RELATION.to_string())] {
                bad.push(format!("v{v} n{noise} next in line: {got:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `class_newer_state_time_words_show_no_issue` (ns-resid NS-7): a later row on the object that shares only a time-reference word
/// with a code-less blocked row (`last`, a weekday, `latest`, `today`, `previously`, `current`) says when something happened, not
/// what, so it does not show the blocked row's issue: it is kept as a later row on the object (`later on`), not as its newer state.
/// Six objects, years 2029-2031, chat / mail / ticket, 0 / 5 / 30 unrelated candidates. Near misses that stay `newer state`: a shared
/// issue word alone, an issue word with a time word, the issue's verb and a weekday.
#[test]
fn class_newer_state_time_words_show_no_issue() {
    let mut bad = Vec::new();
    let n = newer::RELATION.to_string();
    let l = newer::LATER_ON.to_string();
    for (v, obj) in OBJECTS.iter().enumerate() {
        let year = 2029 + v % 3;
        let day = format!("{year}-05-14");
        let later = format!("{year}-05-21");
        let open = json!({"text": format!("The {obj} merge has been stuck since last Tuesday; the latest fix failed today, as it did previously with the current one."), "quote": ""});
        let time_only = [
            format!("The {obj} badge photos were last refreshed."),
            format!("The {obj} lunch rota moved to Tuesday."),
            format!("The {obj} latest newsletter went out."),
            format!("The {obj} office plants were watered today."),
            format!("The {obj} parking passes were previously paper."),
            format!("The {obj} current seating chart is posted."),
        ];
        let issue = [
            format!("The {obj} merge landed."),
            format!("The {obj} fix shipped last night."),
            format!("The {obj} merge is no longer stuck as of Tuesday."),
        ];
        for noise in [0usize, 5, 30] {
            for (i, t) in time_only.iter().enumerate() {
                let c = with_noise(noise, year, vec![cand("c", v + i, &later, "event", "done", t)]);
                let got = picked(&open, obj, &day, &c, &newer::Generic::default());
                if got != vec![("c".to_string(), l.clone())] {
                    bad.push(format!("v{v} n{noise} time word {i} ({t}): {got:?}"));
                }
            }
            for (i, t) in issue.iter().enumerate() {
                let c = with_noise(noise, year, vec![cand("c", v + i, &later, "event", "done", t)]);
                let got = picked(&open, obj, &day, &c, &newer::Generic::default());
                if got != vec![("c".to_string(), n.clone())] {
                    bad.push(format!("v{v} n{noise} issue word {i} ({t}): {got:?}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `class_newer_state_dates_without_own_day` (ns-resid NSYR-2): a candidate whose own stated day does not parse (empty, a bare year,
/// a month only, text) is still read for the dates it carries: its ISO and `M - M/YYYY` dates with their year, and a year-less date
/// against the latest ISO date of the row; NS-YR returned `not a recount` for every such row. Six objects, six stages, years
/// 2029-2031, chat / mail / ticket, 0 / 5 / 30 unrelated candidates. Dropped: an ISO date before the blocked day, a `3 - 4/<year>`
/// range, an ISO and a year-less date both before it, a year-less `Dec-30` read against the row's `<year>-01-04` (the December
/// before a January blocked row). Kept: a later ISO date, an ISO date before and a year-less date after, a year-less date alone (no
/// anchor: not read), no date.
#[test]
fn class_newer_state_dates_without_own_day() {
    let mut bad = Vec::new();
    for (v, obj) in OBJECTS.iter().enumerate() {
        let year = 2029 + v % 3;
        let st = STAGES[v];
        let own = ["", "unknown", "2030", "2030-07", "n/a", "soon"][v];
        let day = format!("{year}-05-14");
        let jan = format!("{year}-01-08");
        let gone = [
            (
                format!("The {obj} canary rollout to {st} failed on {year}-05-02."),
                &day,
            ),
            (
                format!("The {obj} canary rollout to {st} was blocked in 3 - 4/{year}."),
                &day,
            ),
            (
                format!(
                    "The {obj} canary rollout to {st} was deployed on {year}-05-02 and failed on May-03."
                ),
                &day,
            ),
            (
                format!("The {obj} canary rollout to {st} failed on Dec-30, per the {year}-01-04 log."),
                &jan,
            ),
        ];
        let kept = [
            (
                format!("The {obj} canary rollout to {st} cleared on {year}-05-20."),
                &day,
            ),
            (
                format!("The {obj} canary rollout to {st} failed on {year}-05-02 and cleared on May-19."),
                &day,
            ),
            (
                format!("The {obj} canary rollout to {st} failed on May-03."),
                &day,
            ),
            (format!("The {obj} canary rollout to {st} cleared."), &day),
        ];
        for noise in [0usize, 5, 30] {
            let mk = |id: &str, i: usize, t: &str| {
                let mut c = cand(id, v + i, &format!("{year}-05-21"), "event", "done", t);
                c["date"] = json!(own);
                with_noise(noise, year, vec![c])
            };
            for (i, (t, d)) in gone.iter().enumerate() {
                let open = json!({"text": format!("The {obj} rollout to {st} is blocked by the failed canary."), "quote": ""});
                let got = picked(&open, obj, d, &mk("x", i, t), &newer::Generic::default());
                if !got.is_empty() {
                    bad.push(format!("v{v} n{noise} own {own:?} recount {i} attached: {got:?}"));
                }
            }
            for (i, (t, d)) in kept.iter().enumerate() {
                let open = json!({"text": format!("The {obj} rollout to {st} is blocked by the failed canary."), "quote": ""});
                let got = picked(&open, obj, d, &mk("k", i, t), &newer::Generic::default());
                if got != vec![("k".to_string(), newer::RELATION.to_string())] {
                    bad.push(format!(
                        "v{v} n{noise} own {own:?} near miss {i} not attached: {got:?}"
                    ));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
