//! Class-level regression test of XL-1's store side (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; blind audit #9, a ticket whose
//! later state is in another document): `recall.links` names, per document of the page, the documents dated within the window (either
//! side, not after `until`) that hold one of its distinctive identifiers: an id its rows write (a ticket, a review, a PIR), or its own
//! key (a ticket's UUID) that a follow-up writes. Invented names, 2029-2031; near misses; growth.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::format_push_string
)] // class tests: a test fails by panicking

use serde_json::{Value, json};
use std::sync::Arc;
use tks_recall::xlink::{ids_in, links};
use tks_sdk::{Api, CreateOptions, OpenOptions, Tks};
use tks_store::Store as _;
use tks_workspace::SettableClock;

fn workspace(dir: &std::path::Path) -> Tks {
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_930_000_000))),
        require_keys: false,
        ..OpenOptions::default()
    };
    Tks::create(dir.join("ws"), &CreateOptions::default(), &opts).unwrap()
}

/// One document: id, source key, date, kind and body.
fn put(tks: &Tks, id: &str, key: &str, date: &str, kind: &str, body: &str) {
    let text = format!("Source: {kind}\nId: {key}\nSubject: {id} notes\nDate: {date}\n\n{body}\n");
    tks.call(
        "documents.put",
        &json!({"external_key": key, "text": text, "date": date, "doc_id": id, "fidelity": "RAW_TRANSCRIPT"}),
    )
    .unwrap();
}

fn linked(v: &Value, k: usize) -> Vec<String> {
    v["links"][k]["linked"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| n["doc_id"].as_str().map(str::to_string))
        .collect()
}

fn uuid(v: usize) -> String {
    format!("{v:x}7c2e9a1-4b3d-4e5f-8a9b-0c1d2e3f4a5{v:x}")
}

/// `class_an_identifier_links_a_document_to_its_follow_up`: six surfaces, each a document A of the page and a document B within the
/// window that continues its item: (0) B, a ticket, writes A's ticket UUID (its key) in a link, nine days LATER; (1) both cite the
/// same short ticket id, a mail and a ticket, five days EARLIER; (2) a review id, a meeting summary and a ticket, the same day; (3) a
/// PIR number written after `PIR`, a design document and a mail; (4) A's row links a ticket whose last path segment is the id that B
/// writes; (5) B writes A's UUID in prose (`follow-up of ...`), thirteen days later. Near misses: an id that names no document, an id
/// deep in an unrelated site's link or in its query string, the same id twenty days away, after `until`, held by five documents of the
/// window (no longer distinctive), two chat documents (XC-1's), a four-digit number. Growth: 0 / 25 unrelated documents.
#[test]
fn class_an_identifier_links_a_document_to_its_follow_up() {
    tks_site::with_site(
        tks_site::Site::example(),
        class_an_identifier_links_a_document_to_its_follow_up_body,
    );
}

fn class_an_identifier_links_a_document_to_its_follow_up_body() {
    for grow in [0usize, 25] {
        let dir = tempfile::tempdir().unwrap();
        let tks = workspace(dir.path());
        for g in 0..grow {
            put(
                &tks,
                &format!("g{g:02}"),
                &format!("g-{g:02}"),
                "2030-06-10",
                "mail",
                &format!("Lunch order {g} for the Saltreed team."),
            );
        }
        let mut bad = Vec::new();
        for v in 0..6usize {
            let year = 2029 + (v % 3);
            let day = |d: u32| format!("{year}-0{}-{d:02}", 3 + v % 4);
            let (a, b) = (format!("a{v}"), format!("b{v}"));
            let (a_key, b_key) = (uuid(v), uuid(v + 8));
            let short = format!("V{}6612094", 3 + v);
            let cr = format!("RV-{}4019377", 2 + v);
            let pir = format!("{}81407", 4 + v);
            // (A's kind, A's body, A's ids as its rows write them, B's kind, B's date, B's body)
            let (ak, abody, ids, bk, bdate, bbody): (&str, String, String, &str, String, String) = match v {
                0 => (
                    "ticket",
                    "The burst was absorbed by retries.".into(),
                    String::new(),
                    "ticket",
                    day(19),
                    format!("Earlier occurrence: https://tix.example.com/{a_key} resolved; RCA filed."),
                ),
                1 => (
                    "mail",
                    format!("Found while investigating {short}."),
                    format!("Found while investigating {short}."),
                    "ticket",
                    day(5),
                    format!("Same signature as {short}; tracking ticket filed."),
                ),
                2 => (
                    "meeting",
                    format!("{cr} is out for review."),
                    format!("Review {cr} is out."),
                    "ticket",
                    day(10),
                    format!("Deployed {cr} to prod."),
                ),
                3 => (
                    "design",
                    format!("See PIR {pir} for the history."),
                    format!("as PIR {pir} found"),
                    "mail",
                    day(12),
                    format!("The action items of PIR {pir} are closed."),
                ),
                4 => (
                    "ticket",
                    "Escalated.".into(),
                    format!("escalated in https://tix.example.com/browse/{short}"),
                    "ticket",
                    day(14),
                    format!("Mitigated {short}: host group replaced."),
                ),
                _ => (
                    "ticket",
                    "Resolved as transient.".into(),
                    String::new(),
                    "mail",
                    day(23),
                    format!("This is the follow-up of {a_key}; the long-term fix is tracked."),
                ),
            };
            put(&tks, &a, &a_key, &day(10), ak, &abody);
            put(&tks, &b, &b_key, &bdate, bk, &bbody);
            // near misses, each its own pair
            let n = |k: &str| format!("n{v}{k}");
            let miss_short = format!("W{}5512077", 3 + v);
            put(
                &tks,
                &n("far"),
                &n("far-k"),
                &format!("{year}-12-28"),
                "ticket",
                &format!("Also {short} and {cr}."),
            );
            put(
                &tks,
                &n("deep"),
                &n("deep-k"),
                &day(11),
                "mail",
                &format!(
                    "dashboard https://metrics.example.com/d/{miss_short}/view?panel=X{}4419220",
                    2 + v
                ),
            );
            let ask = |ids: &str| {
                let x = ids_in(ids, 6);
                json!({"anchors": [{"doc_id": a, "ids": x}], "until": format!("{year}-11-30"), "days": 14})
            };
            let got = linked(&links(&tks, &ask(&ids)).unwrap(), 0);
            if got != vec![b.clone()] {
                bad.push(format!("v{v} +{grow}: {got:?} (want {b})"));
            }
            // an id that names no document links nothing; an id deep in an unrelated link or its query string is not read
            let none = linked(
                &links(
                    &tks,
                    &json!({"anchors": [{"doc_id": a, "ids": [format!("Z{}0912345", 1 + v)]}], "days": 14}),
                )
                .unwrap(),
                0,
            );
            if v != 0 && v != 5 && !none.is_empty() {
                bad.push(format!("v{v} +{grow}: an id of no document linked {none:?}"));
            }
            let deep = ids_in(
                &format!(
                    "see https://metrics.example.com/d/{miss_short}/view?panel=X{}4419220 now",
                    2 + v
                ),
                6,
            );
            if !deep.is_empty() {
                bad.push(format!("v{v}: ids read inside an unrelated link {deep:?}"));
            }
            // after `until` the follow-up is not there yet
            let early = linked(
                &links(&tks, &json!({"anchors": [{"doc_id": a, "ids": ids_in(&ids, 6)}], "until": day(10), "days": 14})).unwrap(),
                0,
            );
            if bdate > day(10) && early.contains(&b) {
                bad.push(format!("v{v} +{grow}: linked past until"));
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }
}

/// `class_a_common_identifier_or_a_chat_pair_is_no_link`: an identifier five documents of the window hold (a pipeline's or an
/// account's) links nothing; two chat documents are XC-1's; a four-digit number is not an identifier. Six surfaces.
#[test]
fn class_a_common_identifier_or_a_chat_pair_is_no_link() {
    let dir = tempfile::tempdir().unwrap();
    let tks = workspace(dir.path());
    let mut bad = Vec::new();
    for v in 0..6usize {
        let year = 2029 + (v % 3);
        let date = format!("{year}-05-1{v}");
        let common = format!("P{}0011223", 4 + v);
        put(
            &tks,
            &format!("c{v}"),
            &uuid(v + 40),
            &date,
            "ticket",
            &format!("Pipeline {common} is blocked."),
        );
        for k in 0..4 {
            put(
                &tks,
                &format!("c{v}o{k}"),
                &format!("c{v}o{k}-k"),
                &date,
                ["mail", "ticket", "meeting", "design"][k],
                &format!("{common} again."),
            );
        }
        let got = linked(
            &links(
                &tks,
                &json!({"anchors": [{"doc_id": format!("c{v}"), "ids": [common]}], "days": 14}),
            )
            .unwrap(),
            0,
        );
        if !got.is_empty() {
            bad.push(format!("v{v}: a common id linked {got:?}"));
        }
        let cr = format!("RV-{}5517203", 1 + v);
        put(
            &tks,
            &format!("sl-{v}a"),
            &format!("sl-C0ABC{v}-20300101"),
            &date,
            "slack",
            &format!("{cr} merged"),
        );
        put(
            &tks,
            &format!("sl-{v}b"),
            &format!("sl-C0XYZ{v}-20300101"),
            &date,
            "slack",
            &format!("{cr} deployed"),
        );
        let got = linked(
            &links(
                &tks,
                &json!({"anchors": [{"doc_id": format!("sl-{v}a"), "ids": [cr]}], "days": 14}),
            )
            .unwrap(),
            0,
        );
        if !got.is_empty() {
            bad.push(format!("v{v}: a chat pair linked {got:?}"));
        }
        if !ids_in(&format!("build {} is green", 4000 + v), 6).is_empty() {
            bad.push(format!("v{v}: a four-digit number read as an id"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

fn seeded(dir: &std::path::Path, person: &str) -> Tks {
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_930_000_000))),
        require_keys: false,
        ..OpenOptions::default()
    };
    Tks::create(
        dir.join("ws"),
        &CreateOptions {
            seed: Some(json!({"persons": {"ivob": {"type": "Person", "name": person, "aliases": [person]}}})),
            ..CreateOptions::default()
        },
        &opts,
    )
    .unwrap()
}

/// A ticket with a `From:` header, a description and message blocks `(author, line)`.
fn ticket(
    tks: &Tks,
    id: &str,
    date: &str,
    title: &str,
    from: &str,
    desc: &[String],
    blocks: &[(String, String)],
) {
    let mut text = format!(
        "Source: ticket\nId: {id}-key\nSubject: {title}\nFrom: {from} (requester: svc-intake)\nDate: {date}\n\n"
    );
    for d in desc {
        text += &format!("{d}\n\n");
    }
    for (i, (who, line)) in blocks.iter().enumerate() {
        text += &format!("--- {who} @ {date}T1{i}:00:00Z (correspondence)\n{line}\n\n");
    }
    tks.call(
        "documents.put",
        &json!({"external_key": format!("{id}-key"), "text": text, "date": date, "doc_id": id, "fidelity": "RAW_TRANSCRIPT"}),
    )
    .unwrap();
}

/// A mail of message blocks `(author, line)` (no `Id:` header: its thread is its subject).
fn mail(tks: &Tks, id: &str, date: &str, title: &str, blocks: &[(String, String)]) {
    let mut text = format!("Source: mail\nSubject: {title}\nDate: {date}\n\n");
    for (i, (who, line)) in blocks.iter().enumerate() {
        text += &format!("--- {who} @ {date}T1{i}:00:00Z\n{line}\n\n");
    }
    tks.call(
        "documents.put",
        &json!({"external_key": format!("{id}-key"), "text": text, "date": date, "doc_id": id, "fidelity": "RAW_TRANSCRIPT"}),
    )
    .unwrap();
}

/// `class_an_automations_lines_are_told_apart` (XP-1, store side): `recall.links` gives each linked document's lines an automation
/// wrote (`auto`) apart from its other lines (`other`), as written (each tested line is a row's quote). Six surfaces (names, groups, years, numbers), 0 / 25 unrelated
/// documents (growth). An automation's line: a role's ARN or a service account (`x-autoops-agent`) as the block author; a line of an
/// author who is no person (`Robot`) repeated, numbers folded, in 5 documents of 4 threads; a ticket body line before any block (by
/// its `From:` header, no person) repeated so. Near misses, all `other`: the same `Robot` writing a line of its own; a login that is
/// no person of the registry writing about the SLA in substance; a registered person posting the broadcast line in 5 documents; a
/// line repeated in only 4 documents, or in 5 mails of 2 threads (subjects); the ticket's own description line. XP-T (debt5-fix
/// D6F-7): a ticket is its own thread (`ticket:<Id>`, A9F-4's key), so a robot's line on 5 tickets that share one title is a broadcast.
#[test]
fn class_an_automations_lines_are_told_apart() {
    for grow in [0usize, 25] {
        for v in 0..6usize {
            let dir = tempfile::tempdir().unwrap();
            let person = [
                "Ivo Brandt",
                "Selma Okafor",
                "Tarek Lund",
                "Mira Castell",
                "Jonas Prey",
                "Ada Wren",
            ][v];
            let tks = seeded(dir.path(), person);
            let year = 2029 + v % 3;
            let day = |d: u32| format!("{year}-0{}-{d:02}", 3 + v % 5);
            let g = [
                "orrin-appsec",
                "telmar-ops",
                "vessa-oncall",
                "quorn-infra",
                "brill-data",
                "sable-edge",
            ][v];
            for k in 0..grow {
                put(
                    &tks,
                    &format!("g{k:02}"),
                    &format!("g-{k:02}"),
                    &day(11),
                    "mail",
                    &format!("Lunch order {k} for the {g} offsite."),
                );
            }
            let id = format!("V{}6612094", 3 + v);
            let sla = format!(
                "Team Queue [{g}](https://tickets.example.invalid/rg/{g}?tab=sla) failed the Initial Reply SLA."
            );
            let pause =
                "[triage-bot] Pausing after 3 failed runs in a row; next try in roughly 24h.".to_string();
            let remind = |n: usize| {
                format!(
                    "Reminder {n}: account 7024777{n}{v} is still not reporting to the cleanup service, please act."
                )
            };
            let status = |n: usize| {
                format!(
                    "This ticket was last updated on {} Mar {year} 05:4{n}Z and is associated with {n} open findings.",
                    10 + n
                )
            };
            let own_robot =
                format!("Robot noted the {g} relay was rebuilt on host {v} today after the drain finished.");
            let human = format!(
                "We missed the Initial Reply SLA on {id} because the pager rotation had a gap; I am fixing the rotation."
            );
            let pers = format!(
                "Status for all {g} tickets: the cleanup job runs tonight and the rows will be gone tomorrow morning."
            );
            let four = format!(
                "Heads up from the {g} intake bot: please attach the runbook link before you resolve this one."
            );
            let two = format!(
                "Heads up from the {g} triage bot: the owner field must name a team, not a person, on every ticket."
            );
            let same_title = format!(
                "Notice from the {g} scanner: this finding stays open until the owner confirms the patch window."
            );
            let desc = format!(
                "The {g} relay drops records when the queue is drained during a deploy (finding {v})."
            );
            ticket(
                &tks,
                "a",
                &day(10),
                &format!("{g} relay drops"),
                "flx-findings",
                &[format!("Investigating {id}.")],
                &[],
            );
            ticket(
                &tks,
                "b",
                &day(12),
                &format!("Follow-up of {id}"),
                "flx-findings",
                &[desc.clone(), status(1)],
                &[
                    (format!("svc:quell-service-role/session-4318{v}"), sla.clone()),
                    (format!("{g}-autoops-agent"), pause.clone()),
                    ("Robot".into(), remind(1)),
                    ("Robot".into(), own_robot.clone()),
                    (format!("ilvarg{v}"), human.clone()),
                    (person.to_string(), pers.clone()),
                    ("Robot".into(), four.clone()),
                    ("Robot".into(), two.clone()),
                    ("Robot".into(), same_title.clone()),
                ],
            );
            // the broadcast: other tickets of other threads (titles), within the window
            for n in 2..7usize {
                let t = format!("Finding {n} of the {g} sweep");
                let mut blocks = vec![
                    ("Robot".to_string(), remind(n)),
                    (person.to_string(), pers.clone()),
                ];
                if n < 5 {
                    blocks.push(("Robot".to_string(), four.clone()));
                }
                ticket(
                    &tks,
                    &format!("o{n}"),
                    &day(5 + u32::try_from(n).unwrap()),
                    &t,
                    "flx-findings",
                    &[status(n)],
                    &blocks,
                );
                // the same line in 5 mails of 2 threads (subjects)
                mail(
                    &tks,
                    &format!("t{n}"),
                    &day(6 + u32::try_from(n).unwrap()),
                    &format!("Triage {} of the {g} queue", n % 2),
                    &[("Robot".to_string(), two.clone())],
                );
                // XP-T: the same line on 5 tickets of ONE title: 5 threads (their ids), a broadcast
                ticket(
                    &tks,
                    &format!("s{n}"),
                    &day(6 + u32::try_from(n).unwrap()),
                    &format!("Security finding for the {g} fleet"),
                    "flx-findings",
                    &[],
                    &[("Robot".to_string(), same_title.clone())],
                );
            }
            // every tested line is the quote of a row of b (the broadcast test runs only for a line a row quotes)
            let mut sql = String::new();
            for (i, q) in [
                &sla,
                &pause,
                &remind(1),
                &status(1),
                &own_robot,
                &human,
                &pers,
                &four,
                &two,
                &desc,
                &same_title,
            ]
            .iter()
            .enumerate()
            {
                sql += &format!(
                    "INSERT INTO commitments (rec_id, kind, text, status, source_doc, observed_at, quote, extractor_ver) VALUES \
                     ('b{i}', 'event', 'row {i}', 'open', 'b', '2030-01-01T00:00:00Z', '{}', 'test');",
                    q.replace('\'', "''")
                );
            }
            tks.with_dispatcher(|x| x.tks.store.execute_batch(&sql))
                .unwrap()
                .unwrap();
            let r = links(
                &tks,
                &json!({"anchors": [{"doc_id": "a", "ids": [id]}], "days": 14}),
            )
            .unwrap();
            let b = &r["links"][0]["linked"][0];
            assert_eq!(b["doc_id"], "b", "v{v} +{grow}: {r}");
            let has = |k: &str, line: &str| {
                b[k].as_array()
                    .unwrap()
                    .iter()
                    .any(|x| x.as_str() == Some(line.trim()))
            };
            let mut bad = Vec::new();
            for (what, line) in [
                ("an ARN's SLA notice", &sla),
                ("a service account's pause", &pause),
                ("a robot's broadcast", &remind(1)),
                ("a broadcast body line", &status(1)),
                ("a robot's line on 5 tickets of one title", &same_title),
            ] {
                if !has("auto", line) || has("other", line) {
                    bad.push(format!("{what} is not an automation's: {line}"));
                }
            }
            for (what, line) in [
                ("the robot's own line", &own_robot),
                ("a person's SLA line", &human),
                ("a registered person's repeated line", &pers),
                ("a line of 4 documents", &four),
                ("a line of 2 threads", &two),
                ("the ticket's own description", &desc),
            ] {
                if has("auto", line) || !has("other", line) {
                    bad.push(format!("{what} is an automation's: {line}"));
                }
            }
            assert!(bad.is_empty(), "v{v} +{grow}: {bad:#?}\n{b}");
        }
    }
}
