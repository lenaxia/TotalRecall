//! Class-level regression test of CELL-1 (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; blind audit #10 W10X-04, a design table
//! cell's facts staged beside its one record): an open staged fact of a first-page document whose multi-word subject a first-page row
//! of that document names word for word, and that holds two or more content words of the question, joins the first page (marked
//! unconfirmed). Invented names, years 2029-2031; near misses; growth 0 / 5 / 30 unrelated documents, each with its own cell.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::format_push_string
)] // class tests: a test fails by panicking

use serde_json::json;
use std::sync::Arc;
use tks_recall::{Backed, recall};
use tks_sdk::{Api, CreateOptions, OpenOptions, Tks};
use tks_store::Store as _;
use tks_workspace::{SettableClock, WorkspacePolicies};

fn workspace(dir: &std::path::Path) -> Tks {
    let opts = OpenOptions {
        clock: Some(Arc::new(SettableClock::at(1_930_000_000))),
        require_keys: false,
        ..OpenOptions::default()
    };
    Tks::create(
        dir.join("ws"),
        &CreateOptions {
            policies: Some(WorkspacePolicies::default()),
            ..CreateOptions::default()
        },
        &opts,
    )
    .unwrap()
}

fn put(tks: &Tks, id: &str, date: &str, kind: &str, body: &str) {
    let text = format!("Source: {kind}\nId: {id}\nSubject: {id} notes\nDate: {date}\n\n{body}\n");
    tks.call(
        "documents.put",
        &json!({"external_key": id, "text": text, "date": date, "doc_id": id, "fidelity": "DESIGN_DOC"}),
    )
    .unwrap();
}

fn q(t: &str) -> String {
    t.replace('\'', "''")
}

/// An open staged fact (surfaces as written, no entity) of `doc` whose quote is `quote`.
fn staged(
    n: &str,
    subject: &str,
    predicate: &str,
    object: &str,
    quote: &str,
    doc: &str,
    day: &str,
) -> String {
    format!(
        "INSERT INTO staged_facts (fact_id, claim_key, subject, predicate, qualifiers_json, slot_key, object, object_entity_id, \
         observed_at, ingested_at, assertion_mode, time_resolution, source_fidelity, source_doc, source_spans_json, extractor_ver, \
         subject_surface, object_surface, subject_entity_id, doc_id) VALUES ('{n}', 'k{n}', '{s}', '{predicate}', '[]', 's{n}', '{o}', \
         NULL, '{day}', '{day}T00:00:00Z', 'OBSERVATION', 'day', 'DESIGN_DOC', '{doc}.md', '{sp}', 'test', '{s}', '{o}', NULL, '{doc}');",
        s = q(subject),
        o = q(object),
        sp = q(&json!([quote]).to_string()),
    )
}

/// An open record of `doc` (`kind` risk, blocker, fact-like event) quoting its own text.
fn record(n: &str, kind: &str, status: &str, text: &str, doc: &str, day: &str) -> String {
    format!(
        "INSERT INTO commitments (rec_id, kind, text, status, source_doc, observed_at, quote, extractor_ver) VALUES \
         ('{n}', '{kind}', '{t}', '{status}', '{doc}.md', '{day}', '{t}', 'test');",
        t = q(text)
    )
}

fn run(tks: &Tks, sql: &str) {
    tks.with_dispatcher(|x| x.tks.store.execute_batch(sql))
        .unwrap()
        .unwrap();
}

/// The recall's backend, counting CELL-1's searches (a `facts.search` of staged rows).
struct Counting<'a>(Backed<'a>, std::sync::atomic::AtomicUsize);

impl tks_sdk::Api for Counting<'_> {
    fn call(&self, op: &str, req: &serde_json::Value) -> Result<serde_json::Value, tks_sdk::TksError> {
        if op == "facts.search" && req.get("kind").is_some_and(|k| k.to_string().contains("staged")) {
            self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        self.0.call(op, req)
    }
}

struct Case {
    name: &'static str,
    kind: &'static str,
    question: &'static str,
    /// the first-page record (kind, text)
    row: (&'static str, &'static str),
    /// the cell's staged facts (subject, predicate, object, quote)
    cell: Vec<(&'static str, &'static str, &'static str, &'static str)>,
    /// quotes that must be on page 1 / must not be
    want: Vec<&'static str>,
    not: Vec<&'static str>,
}

/// `class_cell_staged_facts_join_the_page`.
#[test]
fn class_cell_staged_facts_join_the_page() {
    let (checked, bad) = check(&cell_cases(), &|_, _, _, _, _| {});
    assert_eq!(checked, 27);
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The cells of CELL-1's class test (6 cells and 3 near misses).
fn cell_cases() -> Vec<Case> {
    vec![
        Case {
            name: "design cell: config and review",
            kind: "design",
            question: "How much Vellum Ledger write throughput does Ferro Gate need, and why won't raising the limit fix it?",
            row: (
                "risk",
                "Ferro Gate needs roughly 1,400 TPS of Vellum Ledger write capacity in each zone, and raising the limit by itself will not work since the worker pool is the choke point.",
            ),
            cell: vec![
                (
                    "Vellum Ledger write capacity",
                    "part_of",
                    "Quartz Config",
                    "Each worker account sets its own limit in Quartz Config.",
                ),
                (
                    "Vellum Ledger write capacity",
                    "depends_on",
                    "ashgrove",
                    "Ashgrove signs off every change to the limit.",
                ),
            ],
            want: vec![
                "Each worker account sets its own limit in Quartz Config.",
                "Ashgrove signs off every change to the limit.",
            ],
            not: vec![],
        },
        Case {
            name: "mail: a retention window",
            kind: "mail",
            question: "What is the Orrin archive retention window and who approves changes to the Orrin archive?",
            row: (
                "event",
                "The Orrin archive retention window was raised to 400 days after the Pellow audit.",
            ),
            cell: vec![(
                "Orrin archive retention",
                "depends_on",
                "Larch council",
                "Changes are approved by the Larch council only.",
            )],
            want: vec!["Changes are approved by the Larch council only."],
            not: vec![],
        },
        Case {
            name: "ticket: a blocker names the cell",
            kind: "ticket",
            question: "Why is the Saltreed export queue blocked and what limits the Saltreed export queue?",
            row: (
                "blocker",
                "The Saltreed export queue is blocked until the Kestrel quota for the Saltreed export queue is raised.",
            ),
            cell: vec![(
                "Saltreed export queue",
                "uses",
                "Kestrel quota",
                "The queue is capped by the Kestrel quota of 12 shards per account",
            )],
            want: vec!["The queue is capped by the Kestrel quota of 12 shards per account"],
            not: vec![],
        },
        Case {
            name: "meeting: two staged rows, the cap is two",
            kind: "meeting",
            question: "How does the Marrow cache refresh run and how often does the Marrow cache refresh fail?",
            row: (
                "risk",
                "How often the Marrow cache refresh run fails: about once a week, when the Dunmore node restarts during the refresh.",
            ),
            cell: vec![
                (
                    "Marrow cache refresh",
                    "uses",
                    "Fenwick scheduler",
                    "The refresh is triggered by the Fenwick scheduler every 6 hours",
                ),
                (
                    "Marrow cache refresh",
                    "depends_on",
                    "Dunmore node",
                    "The Dunmore node serves every read of it",
                ),
                (
                    "Marrow cache refresh",
                    "related_to",
                    "Ravel runbook",
                    "The Ravel runbook covers the restart in step 4",
                ),
            ],
            want: vec!["The refresh is triggered by the Fenwick scheduler every 6 hours"],
            not: vec![],
        },
        Case {
            name: "design: a table row as the record",
            kind: "design",
            question: "What does the Pennant intake lambda write to and what throttles the Pennant intake lambda?",
            row: (
                "risk",
                "| Pennant intake lambda | writes to Hensley store | throttled at 50 calls per second by the Hensley gateway |",
            ),
            cell: vec![(
                "Pennant intake lambda",
                "uses",
                "Hensley gateway",
                "Concurrency reserved at 40 in the Quarry account",
            )],
            want: vec!["Concurrency reserved at 40 in the Quarry account"],
            not: vec![],
        },
        Case {
            name: "mail: the subject in other case",
            kind: "mail",
            question: "Who owns the larch billing feed and when does the larch billing feed run?",
            row: (
                "event",
                "Larch Billing Feed moved to the Sorrel team on Monday; the Larch Billing Feed runs nightly.",
            ),
            cell: vec![(
                "larch billing feed",
                "depends_on",
                "Sorrel team",
                "Pages go to the Sorrel on-call alias",
            )],
            want: vec!["Pages go to the Sorrel on-call alias"],
            not: vec![],
        },
        // near misses: none of these staged rows joins page 1
        Case {
            name: "one-word subject",
            kind: "design",
            question: "How much Quillon write throughput does Brindle need, and why won't raising the limit fix it?",
            row: (
                "risk",
                "Brindle needs about 300 TPS of Quillon write throughput through Zeta, and raising the limit alone does not help.",
            ),
            cell: vec![(
                "Zeta",
                "part_of",
                "Tamsin Config",
                "Keeps a copy of the tables in Tamsin Config",
            )],
            want: vec![],
            not: vec!["Keeps a copy of the tables in Tamsin Config"],
        },
        Case {
            name: "subject shares one question word",
            kind: "design",
            question: "How much Gable write throughput does Corvane need, and why won't raising the limit fix it?",
            row: (
                "risk",
                "Corvane needs about 500 TPS of Gable write throughput; the Fyfe proxy pool also sits in front of it.",
            ),
            cell: vec![(
                "Fyfe proxy pool",
                "uses",
                "Odalys host set",
                "Fyfe proxy pool runs on the Odalys host set",
            )],
            want: vec![],
            not: vec!["Fyfe proxy pool runs on the Odalys host set"],
        },
        Case {
            name: "subject not named by the row",
            kind: "design",
            question: "How much Lumen relay write throughput does Hollin need, and why won't raising the Lumen relay limit fix it?",
            row: (
                "risk",
                "Hollin needs about 700 TPS, and raising the limit alone does not help.",
            ),
            cell: vec![(
                "Lumen relay write path",
                "part_of",
                "Pellow Config",
                "Lumen relay write path is set in Pellow Config",
            )],
            want: vec![],
            not: vec![],
        },
    ]
}

/// Every case at growth 0 / 5 / 30: the record on page 1, `want` on it, `not` off it, no marker leaked.
/// `extra` checks a page further (the case, the page, the growth, the failures).
type Extra<'a> = &'a dyn Fn(&Case, &serde_json::Value, usize, usize, &mut Vec<String>);

fn check(cases: &[Case], extra: Extra<'_>) -> (usize, Vec<String>) {
    let mut bad = Vec::new();
    let mut checked = 0;
    for grow in [0usize, 5, 30] {
        for (v, c) in cases.iter().enumerate() {
            let dir = tempfile::tempdir().unwrap();
            let tks = workspace(dir.path());
            let year = 2029 + v % 3;
            let day = |d: u32| format!("{year}-05-{d:02}");
            let mut sql = String::new();
            // the question's document: its record, the cell's staged facts, and 30 rows that hold the question's words so the
            // staged facts rank below the first page
            put(
                &tks,
                "cell",
                &day(12),
                c.kind,
                &format!("{}\n\nCell notes.", c.row.1),
            );
            sql += &record("r0", c.row.0, "open", c.row.1, "cell", &day(12));
            for (i, (s, p, o, qt)) in c.cell.iter().enumerate() {
                sql += &staged(&format!("c{i}"), s, p, o, qt, "cell", &day(12));
            }
            let words: Vec<&str> = c
                .question
                .trim_end_matches('?')
                .split_whitespace()
                .filter(|w| w.len() > 3)
                .collect();
            // the subject's words are common: 80 short rows of other documents hold them with more of the question's words
            let subj: Vec<String> = c
                .cell
                .first()
                .map(|x| x.0.split_whitespace().map(str::to_string).collect())
                .unwrap_or_default();
            for f in 0..80 {
                let d = format!("f{f:02}");
                let line = format!(
                    "{} {}: {} {} {} {} check {f}.",
                    subj.first().map_or("", String::as_str),
                    subj.get(1).map_or("", String::as_str),
                    words[f % words.len()],
                    words[(f + 1) % words.len()],
                    words[(f + 2) % words.len()],
                    words[(f + 3) % words.len()]
                );
                put(&tks, &d, &day(3), "mail", &line);
                sql += &record(&format!("fr{f}"), "event", "done", &line, &d, &day(3));
            }
            // unrelated documents with cells of their own
            for g in 0..grow {
                let d = format!("u{g:02}");
                let line = format!("The Amber board {g} needs a new owner before the audit.");
                put(&tks, &d, &day(2), "design", &line);
                sql += &record(&format!("ur{g}"), "risk", "open", &line, &d, &day(2));
                sql += &staged(
                    &format!("ug{g}"),
                    &format!("Amber board {g}"),
                    "part_of",
                    "Basalt hub",
                    "Kept in the Basalt hub",
                    &d,
                    &day(2),
                );
            }
            run(&tks, &sql);
            let api = Counting(Backed(&tks), std::sync::atomic::AtomicUsize::new(0));
            let page = recall(
                &api,
                &json!({"question": c.question, "as_of": format!("{year}-12-31")})
                    .as_object()
                    .cloned()
                    .unwrap(),
            )
            .unwrap();
            let text = page.to_string();
            if !text.contains(&c.row.1[..30]) {
                bad.push(format!("{} (+{grow}): the record is not on page 1", c.name));
            }
            for w in &c.want {
                if !text.contains(w) {
                    bad.push(format!("{} (+{grow}): missing {w:?}", c.name));
                }
            }
            for w in &c.not {
                if text.contains(w) {
                    bad.push(format!("{} (+{grow}): has {w:?}", c.name));
                }
            }
            extra(
                c,
                &page,
                grow,
                api.1.load(std::sync::atomic::Ordering::SeqCst),
                &mut bad,
            );
            if text.contains("_cell_of") {
                bad.push(format!("{} (+{grow}): the marker leaks", c.name));
            }
            checked += 1;
        }
    }
    (checked, bad)
}

/// `class_staged_fragment_needs_its_own_subject` (SC-FRAG, debt9-fix): a staged row joins page 1 only when its claim has a subject of
/// its own; the page line shows the claim, not the staged subject. Each cell holds a fragment (verb first, a participle phrase, a
/// lower-case predicate that continues the subject, an imperative, a bare pronoun, a table row, the bare subject) beside a near miss
/// that names its own subject in a form the test must keep (a lead-in before a comma, a lower-case determiner, a gerund noun, the
/// subject itself in lower case, a quantifier).
#[test]
fn class_staged_fragment_needs_its_own_subject() {
    let cell = |s: &'static str, o: &'static str, frag: &'static str, own: &'static str| {
        vec![(s, "related_to", o, frag), (s, "related_to", o, own)]
    };
    let cases = vec![
        Case {
            name: "design: verb first",
            kind: "design",
            question: "How often does the Tolland job sync overnight, which downstream report needs its output, and why might delays matter?",
            row: (
                "risk",
                "The Tolland sync job runs nightly and the Tolland sync job feeds the Brisk report.",
            ),
            cell: cell(
                "Tolland sync job",
                "Merrow bucket",
                "is late by two weeks against the plan",
                "The Tolland sync job writes its checkpoints to the Merrow bucket.",
            ),
            want: vec!["The Tolland sync job writes its checkpoints to the Merrow bucket."],
            not: vec!["is late by two weeks against the plan"],
        },
        Case {
            name: "mail: a participle phrase",
            kind: "mail",
            question: "How often does the Ostrey job sync overnight, which downstream report needs its output, and why might delays matter?",
            row: (
                "risk",
                "The Ostrey sync job runs nightly and the Ostrey sync job feeds the Brisk report.",
            ),
            cell: cell(
                "Ostrey sync job",
                "Pell committee",
                "Gated by the Pell committee before each run",
                "Every run of it waits for the Pell committee.",
            ),
            want: vec!["Every run of it waits for the Pell committee."],
            not: vec!["Gated by the Pell committee before each run"],
        },
        Case {
            name: "meeting: a lower-case predicate continues the subject",
            kind: "meeting",
            question: "How long does the Corrie rebuild of the index take per partition, what slows large shards down, and which plan replaces the current approach?",
            row: (
                "risk",
                "The Corrie index rebuild stalls on large shards; the Corrie index rebuild needs a new plan.",
            ),
            cell: cell(
                "Corrie index rebuild",
                "Pembry supplier",
                "pending a fix from the Pembry supplier",
                "the Pembry supplier ships its fix in March 2030",
            ),
            want: vec!["the Pembry supplier ships its fix in March 2030"],
            not: vec!["pending a fix from the Pembry supplier"],
        },
        Case {
            name: "chat: an imperative",
            kind: "chat",
            question: "How long does the Harlow rebuild of the index take per partition, what slows large shards down, and which plan replaces the current approach?",
            row: (
                "blocker",
                "The Harlow index rebuild stalls on large shards; the Harlow index rebuild needs a new plan.",
            ),
            cell: cell(
                "Harlow index rebuild",
                "Tamber console",
                "Check the Tamber console before each wave",
                "Previously, the wave used the Tamber console for sign-off.",
            ),
            want: vec!["Previously, the wave used the Tamber console for sign-off."],
            not: vec!["Check the Tamber console before each wave"],
        },
        Case {
            name: "ticket: a bare pronoun",
            kind: "ticket",
            question: "How often does the Quill job sync overnight, which downstream report needs its output, and why might delays matter?",
            row: (
                "blocker",
                "The Quill sync job runs nightly and the Quill sync job feeds the Brisk report.",
            ),
            cell: cell(
                "Quill sync job",
                "Larkin farm",
                "It moved to the Larkin farm in May 2031.",
                "Billing exports moved to the Larkin farm after the incident.",
            ),
            want: vec!["Billing exports moved to the Larkin farm after the incident."],
            not: vec!["It moved to the Larkin farm in May 2031."],
        },
        Case {
            name: "design: a table row",
            kind: "design",
            question: "Who owns the Rook rotation of the pager, how frequently does coverage switch hands, and where are gaps documented?",
            row: (
                "risk",
                "The Rook pager rotation is owned by nobody; coverage switches hands frequently and gaps are documented nowhere.",
            ),
            cell: cell(
                "Rook pager rotation",
                "Sable crew",
                "| Owner | Sable crew | weekly |",
                "The Sable crew owns the weekly handover.",
            ),
            want: vec!["The Sable crew owns the weekly handover."],
            not: vec!["| Owner | Sable crew | weekly |"],
        },
        Case {
            name: "ticket: the bare subject",
            kind: "ticket",
            question: "How long does the Fallow rebuild of the index take per partition, what slows large shards down, and which plan replaces the current approach?",
            row: (
                "blocker",
                "The Fallow index rebuild stalls on large shards; the Fallow index rebuild needs a new plan.",
            ),
            cell: cell(
                "Fallow index rebuild",
                "shards",
                "the Fallow index rebuild",
                "fallow index rebuild takes four hours per shard",
            ),
            want: vec!["fallow index rebuild takes four hours per shard"],
            not: vec!["\"the Fallow index rebuild\""],
        },
        Case {
            name: "mail: a conditional lead-in with a short code",
            kind: "mail",
            question: "How often does the Vole job sync overnight, which downstream report needs its output, and why might delays matter?",
            row: (
                "risk",
                "The Vole sync job runs nightly and the Vole sync job feeds the Brisk report.",
            ),
            cell: cell(
                "Vole sync job",
                "QA run",
                "is waiting on the QA run",
                "If QA passes, the Vole build ships on Friday.",
            ),
            want: vec!["If QA passes, the Vole build ships on Friday."],
            not: vec!["is waiting on the QA run"],
        },
    ];
    let (checked, bad) = check(&cases, &|_, _, _, _, _| {});
    assert_eq!(checked, 24);
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `class_added_staged_row_says_unconfirmed` (SC-MARK, debt9-fix): a staged row CELL-1 added says on the default page that it is
/// unconfirmed: its text line is tagged `[staged, unconfirmed]` and its index row keeps the `unconfirmed` flag; the text block and the
/// index stay within the page's bytes. CELL-1's six cells (design / mail / ticket / meeting) and three near misses (no row added, so
/// no line is tagged), x 0 / 5 / 30 unrelated documents.
#[test]
fn class_added_staged_row_says_unconfirmed() {
    let tagged = std::cell::Cell::new(0usize);
    let marked = |c: &Case, page: &serde_json::Value, grow: usize, _: usize, bad: &mut Vec<String>| {
        let text = tks_recall::render(page);
        let index = tks_recall::index(page);
        let lines: Vec<&str> = text
            .lines()
            .filter(|l| l.contains("[staged, unconfirmed]"))
            .collect();
        if c.want.is_empty() && !lines.is_empty() {
            bad.push(format!(
                "{} (+{grow}): a near miss has tagged lines: {lines:?}",
                c.name
            ));
        }
        if !lines.is_empty() {
            tagged.set(tagged.get() + 1);
        }
        for l in &lines {
            if !c.want.iter().any(|w| l.contains(w)) {
                bad.push(format!("{} (+{grow}): tagged a row it did not add: {l}", c.name));
            }
        }
        let flagged = index.to_string().matches("\"unconfirmed\"").count();
        if flagged != lines.len() {
            bad.push(format!(
                "{} (+{grow}): {flagged} index rows flagged, {} lines",
                c.name,
                lines.len()
            ));
        }
        if text.len() + index.to_string().len() > tks_recall::PAGE_BYTES + 1_000 {
            bad.push(format!("{} (+{grow}): the page is too long", c.name));
        }
    };
    let (checked, bad) = check(&cell_cases(), &marked);
    assert_eq!(checked, 27);
    // 4 of the 6 cells reach the page only through CELL-1 (the other two rank there by themselves, untagged), at every growth
    assert_eq!(tagged.get(), 12, "{bad:#?}");
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `class_restating_staged_rows_take_one_slot` (SC-DUP, debt9-fix): two staged rows of one cell that say the same thing (one holds
/// most of the other's content words) take one of CELL-1's two slots, the one that says more; the third row of the cell gets the other
/// slot. Six cells (design / mail / ticket / meeting / chat), the restating row first or second; near misses: two rows of one subject
/// that say different things (both kept, the third left out at the cap), and a restating row of ANOTHER subject (no slot shared).
#[test]
fn class_restating_staged_rows_take_one_slot() {
    // (kind, template, name, rows in search order, want, not)
    type V = (
        &'static str,
        bool,
        &'static str,
        [&'static str; 3],
        [usize; 2],
        usize,
    );
    let a = |n: &str| {
        (
            format!(
                "How often does the {n} job sync overnight, which downstream report needs its output, and why might delays matter?"
            ),
            format!("The {n} sync job runs nightly and the {n} sync job feeds the Brisk report."),
            format!("{n} sync job"),
        )
    };
    let c = |n: &str| {
        (
            format!(
                "How long does the {n} rebuild of the index take per partition, what slows large shards down, and which plan replaces the current approach?"
            ),
            format!("The {n} index rebuild stalls on large shards; the {n} index rebuild needs a new plan."),
            format!("{n} index rebuild"),
        )
    };
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let vs: [V; 8] = [
        (
            "design",
            true,
            "Tolland",
            [
                "The checkpoint copy moves to the Merrow bucket on 2030-04-02.",
                "The checkpoint copy was not finished on time and moves to the Merrow bucket on 2030-04-02.",
                "Every retry of it pages the Sable crew.",
            ],
            [1, 2],
            0,
        ),
        (
            "mail",
            false,
            "Fallow",
            [
                "The shard planner was rewritten by the Pell committee last spring and now splits shards by size.",
                "The shard planner now splits shards by size.",
                "Each partition holds about forty million rows.",
            ],
            [0, 2],
            1,
        ),
        (
            "ticket",
            true,
            "Ostrey",
            [
                "Replays of failed loads go to the Larkin farm.",
                "Since the incident, replays of failed loads go to the Larkin farm every Tuesday.",
                "The Corrie supplier owns the loader binary.",
            ],
            [1, 2],
            0,
        ),
        (
            "meeting",
            false,
            "Harlow",
            [
                "The Tamber console shows rebuild progress per shard and alerts the Rook team on stalls.",
                "The Tamber console shows rebuild progress per shard.",
                "A full rebuild costs about nine hours of cluster time.",
            ],
            [0, 2],
            1,
        ),
        (
            "chat",
            true,
            "Quill",
            [
                "The export manifest is signed by the Brisk key.",
                "The export manifest is signed by the Brisk key before upload to the Merrow bucket.",
                "Two operators review each failed run.",
            ],
            [1, 2],
            0,
        ),
        (
            "design",
            false,
            "Pembry",
            [
                "The rebuild runs in the Sable window between two and five in the morning.",
                "The rebuild runs in the Sable window.",
                "Large shards are split in four before the copy.",
            ],
            [0, 2],
            1,
        ),
        // near misses: rows of one cell that share words but each say something of their own keep their slots
        (
            "ticket",
            true,
            "Corvane",
            [
                "The checkpoint copy moves to the Merrow bucket each night.",
                "The checkpoint copy is checked by the Sable crew each night.",
                "",
            ],
            [0, 1],
            2,
        ),
        (
            "mail",
            false,
            "Brindle",
            [
                "The rebuild runs in the Sable window on weekdays.",
                "The rebuild runs on spare hosts of the Rook pool on weekdays.",
                "",
            ],
            [0, 1],
            2,
        ),
    ];
    let mut cases = Vec::new();
    for (kind, tmpl, n, rows, want, not) in vs {
        let (q, row, subj) = if tmpl { a(n) } else { c(n) };
        let subj = leak(subj);
        cases.push(Case {
            name: leak(format!("{kind}: {n}")),
            kind,
            question: leak(q),
            row: ("risk", leak(row)),
            cell: rows
                .iter()
                .map(|t| (subj, "related_to", "Merrow bucket", *t))
                .collect(),
            want: want.iter().map(|i| rows[*i]).collect(),
            not: if rows[not].is_empty() {
                vec![]
            } else {
                vec![leak(format!("\"{}\"", rows[not]))]
            },
        });
    }
    let (checked, bad) = check(&cases, &|_, _, _, _, _| {});
    assert_eq!(checked, 24);
    assert!(bad.is_empty(), "{bad:#?}");
}

/// `class_cell_search_only_when_a_row_names_a_subject` (debt9-fix SC-COST): CELL-1 searches the staged rows only when a first-page
/// row of a document names, word for word, a 2+-word subject of an open staged fact of that document that holds two question words
/// (`recall.cells`, read once per read token); its pages are unchanged. SC-1's 6 cells search once each; the near misses (a one-word
/// subject, a subject with one question word, a subject the row does not name) and a cell whose staged subjects no row writes never
/// search; x 0 / 5 / 30 unrelated documents with cells of their own.
#[test]
fn class_cell_search_only_when_a_row_names_a_subject() {
    let mut cases = cell_cases();
    cases.push(Case {
        name: "staged rows no first-page row names",
        kind: "mail",
        question: "Who runs the Osprey intake queue on weekends, and which Osprey intake alarms page the weekend shift?",
        row: (
            "event",
            "The Osprey intake queue is run by the Brisk desk on weekends, and its alarms page the Brisk desk.",
        ),
        cell: vec![(
            "Osprey export batch",
            "uses",
            "Larkin farm",
            "The export batch copies its files to the Larkin farm.",
        )],
        want: vec![],
        not: vec![],
    });
    let searched = |c: &Case, _: &serde_json::Value, grow: usize, n: usize, bad: &mut Vec<String>| {
        let names = c
            .cell
            .iter()
            .any(|x| c.row.1.to_lowercase().contains(&x.0.to_lowercase()));
        let words = c.cell.iter().any(|x| {
            x.0.split_whitespace().filter(|w| c.question.contains(*w)).count() >= 2
                && x.0.split_whitespace().count() >= 2
        });
        let want = usize::from(names && words);
        if n != want {
            bad.push(format!("{} (+{grow}): {n} staged searches, want {want}", c.name));
        }
    };
    let (checked, bad) = check(&cases, &searched);
    assert_eq!(checked, 30);
    assert!(bad.is_empty(), "{bad:#?}");
}
