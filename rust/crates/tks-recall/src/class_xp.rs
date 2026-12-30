//! Class-level regression test of XP-1's page side (xl-rowpick; rust-port-common "CLASS-LEVEL REGRESSION TESTS"): a linked
//! document gives its BEST rows, not its newest. The newest rows of a ticket are often an automation's (an SLA notice, a status
//! line, a bot pausing, a ticket-linking line), which say nothing about the item. A fake read side answers `recall.links` from a
//! table, with the lines an automation wrote (`auto`) and the others (`other`) as the store side gives them (its own class test is in
//! `tests/class_xl_store.rs`). Invented names, years 2029-2031.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    clippy::needless_pass_by_value,
    clippy::type_complexity,
    clippy::needless_range_loop
)] // a test fails by panicking; generated rows
use super::*;

/// One row: text, quote, day.
type R = (String, String, String);

#[derive(Default, Clone)]
struct Store {
    rows: Vec<Value>,
    /// (linking document, identifier, linked document, its automation lines, its other lines)
    links: Vec<(String, String, String, Vec<String>, Vec<String>)>,
}

impl Store {
    fn add(&mut self, doc: &str, date: &str, kind: &str, rows: &[R]) {
        for (i, (t, q, day)) in rows.iter().enumerate() {
            self.rows.push(json!({"kind": "commitment", "id": format!("{doc}#{i}"), "doc_id": doc, "doc_date": date,
                                  "doc_title": format!("{kind} {doc}"), "text": t, "quote": q, "status": "open",
                                  "record_kind": "event", "flags": [], "day": day}));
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
                    .filter(|r| !self.links.iter().any(|l| l.2 == s(r, "doc_id")))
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
            "commitments.query" => {
                let doc = s(req, "doc").to_string();
                let out: Vec<Value> = self
                    .rows
                    .iter()
                    .filter(|r| s(r, "doc_id") == doc)
                    .take(lim)
                    .map(|r| {
                        json!({"rec_id": s(r, "id"), "source_doc": s(r, "doc_id"), "doc_date": s(r, "doc_date"),
                               "doc_title": s(r, "doc_title"), "text": s(r, "text"), "quote": s(r, "quote"), "kind": "event",
                               "status": "open", "stated_at": s(r, "day")})
                    })
                    .collect();
                json!({"commitments": out})
            }
            xlink::LINKS_OP => {
                let out: Vec<Value> = req["anchors"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|a| {
                        let d = s(a, "doc_id");
                        let ids: Vec<&str> = a["ids"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .filter_map(Value::as_str)
                            .collect();
                        let linked: Vec<Value> = self
                            .links
                            .iter()
                            .filter(|(from, id, ..)| from == d && ids.contains(&id.as_str()))
                            .map(|(_, id, to, auto, other)| {
                                json!({"doc_id": to, "date": "", "by": [id], "auto": auto, "other": other})
                            })
                            .collect();
                        json!({"doc_id": d, "linked": linked})
                    })
                    .collect();
                json!({"links": out})
            }
            _ => json!({"rows": [], "values": [], "matches": [], "commitments": [], "asks": [], "items": []}),
        })
    }
}

fn ask(st: &dyn Api, q: &str) -> Value {
    recall(st, &json!({"question": q}).as_object().cloned().unwrap()).unwrap()
}

/// The ids of the first page's linked rows, in page order.
fn linked_ids(p: &Value) -> Vec<String> {
    p["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|g| g["rows"].as_array().cloned().unwrap_or_default())
        .filter(|r| !s(r, xlink::LINK_KEY).is_empty())
        .map(|r| s(&r, "id").to_string())
        .collect()
}

const TOPICS: [&str; 6] = [
    "Quillmoor relay drops",
    "Brantleigh shard stalls",
    "Ostravel queue backlog",
    "Pemberly cache misses",
    "Toskane ledger drift",
    "Wexmoor probe timeouts",
];

/// Automation notices of six surfaces: an SLA notice of a role, a status line of a findings service, a bot pausing, a
/// ticket-linking line, a reminder robot, a deployment notifier. Each as (row text, its line in the document).
fn notice(v: usize, k: usize) -> (String, String) {
    let n = (v * 3 + k) % 6;
    let g = [
        "orrin-appsec",
        "telmar-ops",
        "vessa-oncall",
        "quorn-infra",
        "brill-data",
        "sable-edge",
    ][v];
    match n {
        0 => (
            format!("Team queue {g} failed the Initial Reply SLA."),
            format!("Team Queue [{g}](https://tickets.example.invalid/rg/{g}) failed the Initial Reply SLA."),
        ),
        1 => (
            format!(
                "This ticket was last updated on {} Mar and has 1 open finding.",
                10 + v
            ),
            format!(
                "This ticket was last updated on {} Mar 2030 05:4{v}Z and is associated with 1 open findings.",
                10 + v
            ),
        ),
        2 => (
            "The ops agent paused after 3 failed attempts.".to_string(),
            "[triage-bot] Pausing after 3 failed runs in a row; next try in roughly 24h.".to_string(),
        ),
        3 => (
            format!("Internal ticket V{v}5512094 was linked with partner ticket M{v}1182339."),
            format!("Linked internal ticket V{v}5512094 with partner ticket M{v}1182339."),
        ),
        4 => (
            "The cleanup robot reminded that the account is still not reporting.".to_string(),
            format!("Reminder {v}: account 70247770{v} is still not reporting to the cleanup service."),
        ),
        _ => (
            format!(
                "The pipeline notifier posted promotion {} of the canary stage.",
                40 + v
            ),
            format!(
                "Promotion {} of the canary stage was posted by the pipeline notifier.",
                40 + v
            ),
        ),
    }
}

/// Variant `v`: A (a direct document of the question) writes an identifier; B (the linked document) holds `b_rows`, whose `auto`
/// lines an automation wrote. `filler` direct documents, `noise` unrelated rows (corpus growth).
fn case(v: usize, b_rows: &[R], auto: &[String], filler: usize, noise: usize) -> (Store, String) {
    let year = 2029 + v % 3;
    let date = |d: usize| format!("{year}-0{}-{:02}", 2 + v % 7, 3 + d);
    let topic = TOPICS[v];
    let id = format!("V{}3307714", 4 + v);
    let mut st = Store::default();
    st.add(
        &format!("x{v}a"),
        &date(0),
        ["ticket", "mail", "meeting", "design", "ticket", "mail"][v],
        &[(
            format!("{topic} again; see {id} for the history."),
            String::new(),
            date(0),
        )],
    );
    st.add(&format!("x{v}b"), &date(2), "ticket", b_rows);
    for f in 0..filler {
        st.add(
            &format!("x{v}f{f}"),
            &date(1),
            "mail",
            &[(
                format!("{topic}: shift {f} notes for the Saltreed rota."),
                String::new(),
                date(1),
            )],
        );
    }
    for n in 0..noise {
        st.add(
            &format!("x{v}n{n}"),
            &date(1),
            "mail",
            &[(
                format!("Lunch order {n} for the offsite."),
                String::new(),
                date(1),
            )],
        );
    }
    let other: Vec<String> = b_rows
        .iter()
        .map(|r| r.1.clone())
        .filter(|l| !auto.contains(l))
        .collect();
    st.links
        .push((format!("x{v}a"), id, format!("x{v}b"), auto.to_vec(), other));
    (st, format!("What happened with the {topic}?"))
}

/// `class_a_linked_document_gives_its_best_rows`: six surfaces of automation notices (an SLA notice, a findings status line, a bot
/// pausing, a ticket-linking line, a reminder robot, a deployment notifier), each with 0 / 12 direct documents and 0 / 30 unrelated
/// rows (growth). (1) the linked document's two newest rows are notices and its third is the follow-up: the follow-up is linked,
/// no notice; (2) only notices: the document links nothing and the page is the page without the link; (3) a person's row that
/// names the SLA in substance (`we missed the Initial Reply SLA because ...`) is linked; (4) of three human rows the one that holds a
/// word of the question is taken although it is the oldest, with the newest; (5) near miss: a person's row quoting a notice line that is also one of
/// the person's own lines is kept; (6) a quote that is a piece of a role's message header (a time stamp, which every header holds
/// once numbers are folded) is placed by its text as written: the role's.
#[test]
fn class_a_linked_document_gives_its_best_rows() {
    let mut bad = Vec::new();
    for v in 0..6usize {
        let year = 2029 + v % 3;
        let day = |d: usize| format!("{year}-0{}-{:02}", 2 + v % 7, 10 + d);
        let (n0, l0) = notice(v, 0);
        let (n1, l1) = notice(v, 1);
        let auto = vec![l0.clone(), l1.clone()];
        let follow = (
            format!(
                "Ilse Varga filed the root-cause ticket R{v}5590231; the long-term fix is tracked there."
            ),
            format!("filed the root-cause ticket R{v}5590231, long-term fix tracked there ({v})"),
            day(3),
        );
        let older = (
            format!("Host group {v} was replaced and the retries stopped."),
            format!("host group {v} replaced, retries stopped"),
            day(1),
        );
        for (filler, noise) in [(0usize, 0usize), (12, 0), (12, 30)] {
            let tag = format!("v{v} f{filler} n{noise}");
            // (1) two newest rows are notices, the third the follow-up
            let rows = vec![
                (n0.clone(), l0.clone(), day(6)),
                (n1.clone(), l1.clone(), day(5)),
                follow.clone(),
                older.clone(),
            ];
            let (st, q) = case(v, &rows, &auto, filler, noise);
            let mut got = linked_ids(&ask(&st, &q));
            got.sort();
            let b = |i: usize| format!("x{v}b#{i}");
            if got != vec![b(2), b(3)] {
                bad.push(format!(
                    "{tag} (1): {got:?}, want the follow-up and the older human row"
                ));
            }
            // (2) only notices: no link
            let rows = vec![(n0.clone(), l0.clone(), day(6)), (n1.clone(), l1.clone(), day(5))];
            let (st, q) = case(v, &rows, &auto, filler, noise);
            let mut plain = st.clone();
            plain.links[0].1 = format!("Z{v}0912345"); // asked with no identifier of it: no link
            if ask(&st, &q) != ask(&plain, &q) {
                bad.push(format!(
                    "{tag} (2): a document of notices only linked {:?}",
                    linked_ids(&ask(&st, &q))
                ));
            }
            // (3) a person's row that names the SLA in substance is linked
            let sla_human = (
                format!(
                    "We missed the Initial Reply SLA on V{v}0071234 because the pager rotation had a gap; Ilse Varga fixes the rotation."
                ),
                format!(
                    "we missed the Initial Reply SLA on V{v}0071234 because the pager rotation had a gap"
                ),
                day(4),
            );
            let rows = vec![(n0.clone(), l0.clone(), day(6)), sla_human.clone()];
            let (st, q) = case(v, &rows, &auto, filler, noise);
            let got = linked_ids(&ask(&st, &q));
            if got != vec![b(1)] {
                bad.push(format!("{tag} (3): {got:?}, want the person's SLA row"));
            }
        }
        // (4) the row that holds a word of the question is taken although it is the oldest (the page orders a group's rows itself)
        let topic = TOPICS[v];
        let word = topic.split(' ').nth(1).unwrap();
        let rows = vec![
            (
                format!("Lunch moved to the second floor ({v})."),
                format!("lunch moved {v}"),
                day(6),
            ),
            (
                format!("Office plants were watered ({v})."),
                format!("plants watered {v}"),
                day(4),
            ),
            (
                format!("The {word} were traced to one bad host ({v})."),
                format!("{word} traced to one host"),
                day(1),
            ),
        ];
        let (st, q) = case(v, &rows, &[], 0, 0);
        let mut got = linked_ids(&ask(&st, &q));
        got.sort();
        if got != vec![format!("x{v}b#0"), format!("x{v}b#2")] {
            bad.push(format!(
                "v{v} (4): {got:?}, want the row with {word} and the newest"
            ));
        }
        // (5) near miss: a quote that is in an automation's line AND in a person's own line is the person's
        let quoted = (format!("Ilse Varga wrote: {n0}"), l0.clone(), day(7));
        let mut st = case(v, &[quoted, follow.clone()], &auto, 0, 0).0;
        st.links[0].4.push(format!("Ilse Varga wrote: {l0}"));
        let got = linked_ids(&ask(&st, &format!("What happened with the {topic}?")));
        if !got.contains(&format!("x{v}b#0")) {
            bad.push(format!("v{v} (5): {got:?}, the person's quoting row dropped"));
        }
        // (6) a quote that is a piece of a role's message header (its time), which a person's header holds too once numbers are
        // folded: placed by the text as written, it is the role's
        let stamp = format!("@ {}T18:00:4{v}Z (correspondence)", day(8));
        let (n, _) = notice(v, 0);
        let mut st = case(v, &[(n, stamp.clone(), day(8)), follow.clone()], &[], 0, 0).0;
        st.links[0].3 = vec![format!("--- svc:quell-role/session-1{v} {stamp}")];
        st.links[0].4 = vec![
            format!("--- ilvarg{v} @ {}T14:21:2{v}Z (correspondence)", day(2)),
            follow.1.clone(),
        ];
        let got = linked_ids(&ask(&st, &format!("What happened with the {topic}?")));
        if got != vec![format!("x{v}b#1")] {
            bad.push(format!("v{v} (6): {got:?}, the role's header row kept"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `class_line_form_folds_numbers_and_links`: the same notice on two tickets (another date, time, count, id, link) has one form; two
/// different notices do not. Six surfaces.
#[test]
fn class_line_form_folds_numbers_and_links() {
    for v in 0..6usize {
        let (_, a) = notice(v, 0);
        let (_, b) = notice((v + 1) % 6, 0);
        // the same notice, another group name keeps the words apart, another number does not
        let x = format!(
            "Promotion {} of the canary stage was posted at 0{v}:1{v}Z (https://p.example.invalid/{v})",
            40 + v
        );
        let y = format!(
            "Promotion {} of the canary stage was posted at 1{v}:0{v}Z (https://p.example.invalid/{})",
            70 + v,
            v + 9
        );
        assert_eq!(xlink::line_form(&x), xlink::line_form(&y), "v{v}");
        assert_ne!(
            xlink::line_form(&a),
            xlink::line_form(&b),
            "v{v}: two groups' notices are one form"
        );
        assert!(!xlink::line_form(&a).contains("http"), "v{v}");
    }
}
