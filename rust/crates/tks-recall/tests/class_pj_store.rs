//! Class-level regression tests of pipe-join (rust-port-common "CLASS-LEVEL REGRESSION TESTS"; gap-map item 4, blind audit #10
//! W10N-03 / W10N-19: "is pipeline X still blocked?" answered from a blocker and its own resolution while the row that settles it
//! was left off the page).
//! - PJ-1 `class_newer_state_joins_an_objects_names`: a blocked row and the row that settles it name one object differently (its
//!   full name, its numeric id with the kind word, a short name). The store joins them through the registry's aliases or a row
//!   that states the id next to the name, so `recall.newer` offers the settling row.
//! - PJ-2 `class_newer_state_closed_blocker_gives_way`: the newest document holds a blocker AND the done row that closes it; the
//!   blocker is no newer state, so the settling row of that document takes its place.
//!
//! Invented names, years 2029-2031, ticket / mail / chat / meeting documents, near misses, growth 0 / 5 / 30 unrelated documents.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::needless_pass_by_value,
    clippy::too_many_lines,
    clippy::format_push_string
)] // class tests: a test fails by panicking

use serde_json::{Value, json};
use std::sync::Arc;
use tks_recall::newer::{Generic, newer, pick};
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

fn put(tks: &Tks, id: &str, date: &str, kind: &str, body: &str) {
    let text = format!("Source: {kind}\nId: {id}\nSubject: {id} notes\nDate: {date}\n\n{body}\n");
    tks.call(
        "documents.put",
        &json!({"external_key": id, "text": text, "date": date, "doc_id": id, "fidelity": "RAW_TRANSCRIPT"}),
    )
    .unwrap();
}

fn q(s: &str) -> String {
    if s.is_empty() {
        "NULL".into()
    } else {
        format!("'{}'", s.replace('\'', "''"))
    }
}

/// One commitment row: id, kind, status, subject surface, subject entity, document, stated day, text.
#[allow(clippy::too_many_arguments)]
fn row(
    id: &str,
    kind: &str,
    status: &str,
    surface: &str,
    entity: &str,
    doc: &str,
    day: &str,
    text: &str,
) -> String {
    format!(
        "INSERT INTO commitments (rec_id, kind, text, subject_surface, subject_entity_id, status, source_doc, observed_at, stated_at, \
         quote, extractor_ver) VALUES ({}, {}, {}, {}, {}, {}, {}, '{day}T00:00:00Z', '{day}', '', 'test');",
        q(id),
        q(kind),
        q(text),
        q(surface),
        q(entity),
        q(status),
        q(doc)
    )
}

fn entity(id: &str, ty: &str, name: &str, aliases: &[&str]) -> String {
    let mut s = format!(
        "INSERT INTO entities (entity_id, type_id, name) VALUES ({}, {}, {});",
        q(id),
        q(ty),
        q(name)
    );
    for a in aliases {
        s += &format!(
            "INSERT INTO entity_aliases (entity_id, alias) VALUES ({}, {});",
            q(id),
            q(a)
        );
    }
    s
}

fn exec(tks: &Tks, sql: &str) {
    tks.with_dispatcher(|x| x.tks.store.execute_batch(sql))
        .unwrap()
        .unwrap();
}

fn unrelated(tks: &Tks, grow: usize) -> String {
    let mut sql = String::new();
    for g in 0..grow {
        let d = format!("u{g:02}");
        put(tks, &d, "2030-06-10", "mail", &format!("Lunch order {g}."));
        sql += &row(
            &format!("{d}r"),
            "event",
            "done",
            "Saltreed offsite",
            "",
            &d,
            "2030-06-10",
            "Lunch was ordered.",
        );
    }
    sql
}

/// The rows `pick` shows for open row `id` (its text `text`).
fn shown(tks: &Tks, id: &str, text: &str, until: &str) -> Vec<String> {
    let r = newer(tks, &json!({"ids": [id], "until": until})).unwrap();
    let Some(x) = r["rows"].as_array().and_then(|a| a.first()) else {
        return Vec::new();
    };
    let cands: Vec<Value> = x["candidates"].as_array().cloned().unwrap_or_default();
    let set = |k: &str| {
        r[k].as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    };
    let generic = Generic {
        words: set("generic"),
        codes: set("generic_codes"),
    };
    pick(
        &json!({"text": text, "quote": ""}),
        x["subject"].as_str().unwrap_or(""),
        x["day"].as_str().unwrap_or(""),
        &cands,
        &[],
        &generic,
    )
    .iter()
    .map(|r| r["id"].as_str().unwrap_or("").to_string())
    .collect()
}

const KINDS: [&str; 4] = ["ticket", "mail", "chat", "meeting"];

/// One naming variant: (entity id, entity name, the entity's aliases, the open row's (surface, entity), the settling row's
/// (surface, entity), the text of the row that states both (empty: none), and what the open row and the settling row say).
struct Form {
    ent: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
    open: (&'static str, &'static str),
    settle: (&'static str, &'static str),
    both: &'static str,
    blocked: &'static str,
    settled: &'static str,
}

const FORMS: [Form; 6] = [
    // the blocker names the numeric id, the settling row the full name (entity); a row states `<name> pipeline <id>`
    Form {
        ent: "orbit-svc-1a2b",
        name: "OrbitLedgerIngestService",
        aliases: &["OrbitLedgerIngestService"],
        open: ("Pipeline:8812094", ""),
        settle: ("OrbitLedgerIngestService", "orbit-svc-1a2b"),
        both: "Kesh Arlow approved an emergency deploy of OrbitLedgerIngestService pipeline 8812094 to the west wave.",
        blocked: "The north wave promotion is blocked by the failed canary.",
        settled: "The north wave canary passed and every promotion went through.",
    },
    // the other way round: the blocker on the entity, the settling row on `pipeline 7702394`; `pipeline 7702394 (<name>)`
    Form {
        ent: "brant-svc-3c4d",
        name: "BrantleighFeedService",
        aliases: &["BrantleighFeedService"],
        open: ("BrantleighFeedService", "brant-svc-3c4d"),
        settle: ("pipeline 7702394", ""),
        both: "Odile Prane moved pipeline 7702394 (BrantleighFeedService) to the new fleet.",
        blocked: "Every gamma rollout is blocked by the stale ledger snapshot.",
        settled: "The ledger snapshot was refreshed and the gamma rollout resumed.",
    },
    // a short name the registry holds as an alias: the settling row names it, the blocker the full name
    Form {
        ent: "quarry-svc-5e6f",
        name: "QuarryHarvestService",
        aliases: &["QuarryHarvestService", "QHS"],
        open: ("QuarryHarvestService", "quarry-svc-5e6f"),
        settle: ("QHS", ""),
        both: "",
        blocked: "The quarry export to tidewater is blocked by a missing bucket grant.",
        settled: "The bucket grant landed and the tidewater export finished.",
    },
    // the blocker names the short name (no entity link), the settling row the entity
    Form {
        ent: "tide-proj-7a8b",
        name: "Tidepool Launch",
        aliases: &["Tidepool Launch", "TPL-Beacon"],
        open: ("TPL-Beacon", ""),
        settle: ("Tidepool Launch", "tide-proj-7a8b"),
        both: "",
        blocked: "Beacon signoff is blocked on the legal review of the crater banner.",
        settled: "Legal cleared the crater banner and the beacon signoff was given.",
    },
    // `build#N` named by `<name> build N`
    Form {
        ent: "quill-svc-9c0d",
        name: "QuillMarshalService",
        aliases: &["QuillMarshalService"],
        open: ("build#7730412", ""),
        settle: ("QuillMarshalService", "quill-svc-9c0d"),
        both: "QuillMarshalService build 7730412 was tagged for the spring cut.",
        blocked: "The spring cut is blocked because the lint gate rejects the parser module.",
        settled: "The lint gate accepts the parser module now and the spring cut shipped.",
    },
    // `Stack-N` blocker, the settling row on the bare number; `stack 5510287 <name>`
    Form {
        ent: "fenn-svc-1e2f",
        name: "FennwickRouterService",
        aliases: &["FennwickRouterService"],
        open: ("Stack-5510287", ""),
        settle: ("5510287", ""),
        both: "Rollback of stack 5510287 FennwickRouterService finished cleanly.",
        blocked: "The harbor region update is blocked on a drifted route table.",
        settled: "The drifted route table was repaired and the harbor region update completed.",
    },
];

/// `class_newer_state_joins_an_objects_names`: six forms (an id blocker and a full-name settling row, the other way round, a short
/// alias on either side, `build#N`, `Stack-N` against a bare number), the blocked row in a ticket / mail / chat / meeting
/// document, the settling row in a later one; 0 / 5 / 30 unrelated documents. The settling row is shown. Near misses that show
/// nothing: the id joined to the name by another word (`promotion 6630915 of <name>`), an id two entities are stated with, a plain-word
/// alias (`harvest`), the settling row on another object's id.
#[test]
fn class_newer_state_joins_an_objects_names() {
    let mut bad = Vec::new();
    for grow in [0usize, 5, 30] {
        let dir = tempfile::tempdir().unwrap();
        let tks = workspace(dir.path());
        let mut sql = unrelated(&tks, grow);
        for (v, f) in FORMS.iter().enumerate() {
            let year = 2029 + v % 3;
            let day = |d: u32| format!("{year}-05-{d:02}");
            sql += &entity(
                f.ent,
                if f.ent.contains("proj") {
                    "Project"
                } else {
                    "Service"
                },
                f.name,
                f.aliases,
            );
            let (a, b, n) = (format!("a{v}"), format!("b{v}"), format!("n{v}"));
            put(&tks, &a, &day(2), KINDS[v % 4], "Status.");
            put(&tks, &b, &day(20), KINDS[(v + 1) % 4], "Triage.");
            put(&tks, &n, &day(9), KINDS[(v + 2) % 4], "Notes.");
            sql += &row(
                &format!("{a}r"),
                "blocker",
                "blocked",
                f.open.0,
                f.open.1,
                &a,
                &day(2),
                f.blocked,
            );
            sql += &row(
                &format!("{b}r"),
                "event",
                "done",
                f.settle.0,
                f.settle.1,
                &b,
                &day(20),
                f.settled,
            );
            if !f.both.is_empty() {
                sql += &row(
                    &format!("{n}r"),
                    "event",
                    "done",
                    f.name,
                    f.ent,
                    &n,
                    &day(9),
                    f.both,
                );
            }
        }
        exec(&tks, &sql);
        for (v, f) in FORMS.iter().enumerate() {
            let year = 2029 + v % 3;
            let got = shown(&tks, &format!("a{v}r"), f.blocked, &format!("{year}-12-31"));
            if got != vec![format!("b{v}r")] {
                bad.push(format!("+{grow} form {v}: {got:?}"));
            }
        }
        // near misses, each its own object
        let mut nm = entity(
            "marl-svc-3a4b",
            "Service",
            "MarlstoneQueueService",
            &["MarlstoneQueueService"],
        ) + &entity(
            "pell-svc-5c6d",
            "Service",
            "PellucidIndexService",
            &["PellucidIndexService", "harvest"],
        ) + &entity(
            "sorr-svc-7e8f",
            "Service",
            "SorrelGateService",
            &["SorrelGateService"],
        );
        for (d, day) in [("x0", "2030-07-02"), ("x1", "2030-07-09"), ("x2", "2030-07-20")] {
            put(&tks, d, day, "ticket", "Notes.");
        }
        // 1: `promotion 6630915 of <name>` names a part: the id is not the object
        nm += &row(
            "x0p",
            "blocker",
            "blocked",
            "promotion:6630915",
            "",
            "x0",
            "2030-07-02",
            "The harbor wave promotion is blocked by the failed canary.",
        );
        nm += &row(
            "x1p",
            "event",
            "done",
            "MarlstoneQueueService",
            "marl-svc-3a4b",
            "x1",
            "2030-07-09",
            "Ops paused promotion 6630915 of MarlstoneQueueService.",
        );
        nm += &row(
            "x2p",
            "event",
            "done",
            "MarlstoneQueueService",
            "marl-svc-3a4b",
            "x2",
            "2030-07-20",
            "The harbor wave canary passed and the promotion went through.",
        );
        // 2: one id stated with two entities answers to neither
        nm += &row(
            "x0q",
            "blocker",
            "blocked",
            "Pipeline:4419027",
            "",
            "x0",
            "2030-07-02",
            "The cobalt wave promotion is blocked by the failed canary.",
        );
        nm += &row(
            "x1q",
            "event",
            "done",
            "MarlstoneQueueService",
            "marl-svc-3a4b",
            "x1",
            "2030-07-09",
            "MarlstoneQueueService pipeline 4419027 moved.",
        );
        nm += &row(
            "x1r",
            "event",
            "done",
            "SorrelGateService",
            "sorr-svc-7e8f",
            "x1",
            "2030-07-09",
            "SorrelGateService pipeline 4419027 moved.",
        );
        nm += &row(
            "x2q",
            "event",
            "done",
            "SorrelGateService",
            "sorr-svc-7e8f",
            "x2",
            "2030-07-20",
            "The cobalt wave canary passed and the promotion went through.",
        );
        // 3: a plain-word alias joins nothing
        nm += &row(
            "x0s",
            "blocker",
            "blocked",
            "PellucidIndexService",
            "pell-svc-5c6d",
            "x0",
            "2030-07-02",
            "The amber index rebuild is blocked by the quota cap.",
        );
        nm += &row(
            "x2s",
            "event",
            "done",
            "harvest",
            "",
            "x2",
            "2030-07-20",
            "The amber index rebuild finished after the quota cap was raised.",
        );
        // 4: the settling row on another object's id
        nm += &row(
            "x0t",
            "blocker",
            "blocked",
            "SorrelGateService",
            "sorr-svc-7e8f",
            "x0",
            "2030-07-02",
            "The violet gate drain is blocked by a stuck lease.",
        );
        nm += &row(
            "x2t",
            "event",
            "done",
            "pipeline 4419999",
            "",
            "x2",
            "2030-07-20",
            "The stuck lease was released and the violet gate drain completed.",
        );
        exec(&tks, &nm);
        for (id, text) in [
            (
                "x0p",
                "The harbor wave promotion is blocked by the failed canary.",
            ),
            (
                "x0q",
                "The cobalt wave promotion is blocked by the failed canary.",
            ),
            ("x0s", "The amber index rebuild is blocked by the quota cap."),
            ("x0t", "The violet gate drain is blocked by a stuck lease."),
        ] {
            let got = shown(&tks, id, text, "2030-12-31");
            if !got.is_empty() {
                bad.push(format!("+{grow} near miss {id}: {got:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{} failures: {bad:#?}", bad.len());
}

/// One closing variant: the blocker of the newest document, the done row of the same document that closes it, the settling row of
/// that document, the open row's text.
const CLOSING: [(&str, &str, &str, &str); 6] = [
    (
        "Three manual holds that Pirrin set on the cobalt train are still active.",
        "Pirrin released the three manual holds on the cobalt train.",
        "Every cobalt train car left the yard on time.",
        "The cobalt train is blocked.",
    ),
    (
        "Two stale ledger snapshots still hold the gamma rollout at revision 4471209935.",
        "Both stale ledger snapshots were refreshed by RV-55120931 and released the gamma rollout.",
        "The gamma rollout reached every region.",
        "The gamma rollout is blocked by the ledger snapshot.",
    ),
    (
        "The quota cap keeps the amber index rebuild waiting.",
        "Infra lifted the quota cap for the amber index rebuild.",
        "The amber index rebuild finished overnight.",
        "The amber index rebuild is blocked.",
    ),
    (
        "The violet drain waits on a stuck lease that nobody owns.",
        "Mora released the stuck lease that held the violet drain.",
        "The violet drain emptied by noon.",
        "The violet drain is blocked by a lease.",
    ),
    (
        "Legal review of the crater banner is still pending for the beacon signoff.",
        "Legal finished the review of the crater banner for the beacon signoff.",
        "The beacon signoff was given.",
        "The beacon signoff is blocked on legal.",
    ),
    (
        "The drifted harbor route table blocks the region update.",
        "The drifted harbor route table was repaired before the region update.",
        "The region update completed in every harbor zone.",
        "The harbor region update is blocked.",
    ),
];

/// `class_newer_state_closed_blocker_gives_way`: six wordings, the newest document of the object holds a blocker, the done row that
/// closes it and a settling row; the page shows the done row and the settling row, not the closed blocker; 0 / 5 / 30 unrelated
/// documents. Near misses where the blocker stays: the done row shares one uncommon word only; the closing row is in ANOTHER
/// document; the done row is stated before the blocker; the only shared words are time words (`today`, `still`); a done row
/// sharing the words but saying nothing cleared (`reviewed`); a negated clearing (`not lifted`); another id of the same prefix
/// re-enabled.
#[test]
fn class_newer_state_closed_blocker_gives_way() {
    let mut bad = Vec::new();
    for grow in [0usize, 5, 30] {
        let dir = tempfile::tempdir().unwrap();
        let tks = workspace(dir.path());
        let mut sql = unrelated(&tks, grow);
        for (v, (blk, close, settle, _)) in CLOSING.iter().enumerate() {
            let year = 2029 + v % 3;
            let day = |d: u32| format!("{year}-03-{d:02}");
            let obj = format!("MarrowGlen{v}Service");
            let (a, b) = (format!("a{v}"), format!("b{v}"));
            put(&tks, &a, &day(1), KINDS[v % 4], "Status.");
            put(&tks, &b, &day(18), KINDS[(v + 1) % 4], "Triage.");
            sql += &row(&format!("{a}r"), "blocker", "blocked", &obj, "", &a, &day(1), "x");
            sql += &row(
                &format!("{b}k"),
                "blocker",
                "blocked",
                &obj,
                "",
                &b,
                &day(17),
                blk,
            );
            sql += &row(&format!("{b}c"), "event", "done", &obj, "", &b, &day(17), close);
            sql += &row(&format!("{b}s"), "event", "done", &obj, "", &b, &day(17), settle);
        }
        exec(&tks, &sql);
        for (v, (_, _, _, open)) in CLOSING.iter().enumerate() {
            let year = 2029 + v % 3;
            let mut got = shown(&tks, &format!("a{v}r"), open, &format!("{year}-12-31"));
            got.sort();
            if got != vec![format!("b{v}c"), format!("b{v}s")] {
                bad.push(format!("+{grow} wording {v}: {got:?}"));
            }
        }
        // near misses: the blocker stays
        let mut nm = String::new();
        let cases: [(&str, &str, &str, &str, &str); 9] = [
            // (tag, blocker, done row, done row's document (same / other), done row's day)
            (
                "p",
                "The saffron rollout waits on a frozen quota.",
                "The saffron metrics were archived.",
                "same",
                "2030-08-17",
            ),
            (
                "q",
                "The umber export waits on a missing bucket grant.",
                "The missing bucket grant for the umber export was added.",
                "other",
                "2030-08-17",
            ),
            (
                "r",
                "The jasper sync waits on a broken mirror key.",
                "The broken mirror key for the jasper sync was rotated.",
                "same",
                "2030-08-16",
            ),
            (
                "s",
                "Today the onyx gate is still waiting.",
                "Today the reports were still sent.",
                "same",
                "2030-08-17",
            ),
            // shares the blocker's words but says nothing cleared
            (
                "t",
                "Two orchid freezes set by Vell stay active.",
                "The two orchid freezes set by Vell were reviewed.",
                "same",
                "2030-08-17",
            ),
            // a negated clearing
            (
                "u",
                "Two jade freezes set by Vell stay active.",
                "The two jade freezes set by Vell were not lifted.",
                "same",
                "2030-08-17",
            ),
            // two ids sharing a prefix and one word: the other promotion was re-enabled
            (
                "v",
                "Promotions 7731594 and 7731595 of the ulvara wave remain disabled.",
                "Promotion 7731537 of the ulvara wave was re-enabled.",
                "same",
                "2030-08-17",
            ),
            // debt9-fix PJ2-CODES: another stage of the same prefix re-enabled (NS-3's codes: `kxa` / `kxb`)
            (
                "w",
                "The gate-kxa stage of the ember wave remains disabled.",
                "The gate-kxb stage of the ember wave was re-enabled.",
                "same",
                "2030-08-17",
            ),
            // another region of the same name re-enabled (`west-9` / `west-4`)
            (
                "x",
                "Deploys to west-9 of the slate fleet stay frozen by the canary alarm.",
                "Deploys to west-4 of the slate fleet were released after the canary alarm cleared.",
                "same",
                "2030-08-17",
            ),
        ];
        for (t, blk, done, wh, dday) in cases {
            let obj = format!("Cinder{t}LoomService");
            let (a, b, o) = (format!("na{t}"), format!("nb{t}"), format!("n0{t}"));
            put(&tks, &a, "2030-08-01", "ticket", "Status.");
            put(&tks, &b, "2030-08-17", "chat", "Triage.");
            put(&tks, &o, "2030-08-10", "mail", "Other.");
            nm += &row(
                &format!("{a}r"),
                "blocker",
                "blocked",
                &obj,
                "",
                &a,
                "2030-08-01",
                "x",
            );
            nm += &row(
                &format!("{b}k"),
                "blocker",
                "blocked",
                &obj,
                "",
                &b,
                "2030-08-17",
                blk,
            );
            let dd = if wh == "same" { &b } else { &o };
            nm += &row(&format!("{b}c"), "event", "done", &obj, "", dd, dday, done);
        }
        exec(&tks, &nm);
        for (t, blk, _, _, _) in cases {
            let got = shown(&tks, &format!("na{t}r"), blk, "2030-12-31");
            if !got.contains(&format!("nb{t}k")) {
                bad.push(format!("+{grow} near miss {t}: the blocker went: {got:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{} failures: {bad:#?}", bad.len());
}

/// `class_spaced_id_surface_joins_its_object` (debt9-fix PJ-SPACE): a blocker whose subject surface is an id written with a space
/// after its kind word (`promotion 4410293`) joins the object a row states that id with, as `promotion:4410293` does, so the later
/// settling row on the object is shown. Six kind words, ticket / mail / chat / meeting, 0 / 5 / 30 unrelated documents. Near misses:
/// the id stated with two objects; an id no row states with an object.
#[test]
fn class_spaced_id_surface_joins_its_object() {
    const KIND_WORDS: [&str; 6] = ["promotion", "pipeline", "build", "stack", "release", "deploy"];
    let mut bad = Vec::new();
    for grow in [0usize, 5, 30] {
        let dir = tempfile::tempdir().unwrap();
        let tks = workspace(dir.path());
        let mut sql = unrelated(&tks, grow);
        for (v, kw) in KIND_WORDS.iter().enumerate() {
            let year = 2029 + v % 3;
            let day = |d: u32| format!("{year}-07-{d:02}");
            let (ent, name) = (format!("sable{v}-svc"), format!("SableQueue{v}Service"));
            sql += &entity(&ent, "Service", &name, &[]);
            let (a, b, n) = (format!("sa{v}"), format!("sb{v}"), format!("sn{v}"));
            put(&tks, &a, &day(2), KINDS[v % 4], "Status.");
            put(&tks, &b, &day(20), KINDS[(v + 1) % 4], "Triage.");
            put(&tks, &n, &day(9), KINDS[(v + 2) % 4], "Notes.");
            let id = format!("{kw} {}", 4_410_290 + v);
            sql += &row(
                &format!("{a}r"),
                "blocker",
                "blocked",
                &id,
                "",
                &a,
                &day(2),
                "The west wave is blocked by the failed canary.",
            );
            sql += &row(
                &format!("{n}r"),
                "event",
                "done",
                &name,
                &ent,
                &n,
                &day(9),
                &format!("{name} {id} was tagged for the west wave."),
            );
            sql += &row(
                &format!("{b}r"),
                "event",
                "done",
                &name,
                &ent,
                &b,
                &day(20),
                "The west wave canary passed and the wave went out.",
            );
        }
        // near misses: the id stated with two objects; an id no row states with an object
        sql += &entity("tarn-svc", "Service", "TarnGateService", &[]);
        sql += &entity("wick-svc", "Service", "WickGateService", &[]);
        put(&tks, "xa", "2030-08-02", "ticket", "Status.");
        put(&tks, "xn", "2030-08-09", "mail", "Notes.");
        put(&tks, "xb", "2030-08-20", "chat", "Triage.");
        sql += &row(
            "xar",
            "blocker",
            "blocked",
            "promotion 5520881",
            "",
            "xa",
            "2030-08-02",
            "The east wave is blocked by the failed canary.",
        );
        sql += &row(
            "xn1",
            "event",
            "done",
            "TarnGateService",
            "tarn-svc",
            "xn",
            "2030-08-09",
            "TarnGateService promotion 5520881 was tagged.",
        );
        sql += &row(
            "xn2",
            "event",
            "done",
            "WickGateService",
            "wick-svc",
            "xn",
            "2030-08-09",
            "WickGateService promotion 5520881 was tagged.",
        );
        sql += &row(
            "xb1",
            "event",
            "done",
            "TarnGateService",
            "tarn-svc",
            "xb",
            "2030-08-20",
            "The east wave canary passed and the wave went out.",
        );
        sql += &row(
            "yar",
            "blocker",
            "blocked",
            "promotion 5520882",
            "",
            "xa",
            "2030-08-02",
            "The north wave is blocked by the failed canary.",
        );
        exec(&tks, &sql);
        for (v, kw) in KIND_WORDS.iter().enumerate() {
            let year = 2029 + v % 3;
            let got = shown(
                &tks,
                &format!("sa{v}r"),
                "The west wave is blocked by the failed canary.",
                &format!("{year}-12-31"),
            );
            if got != vec![format!("sb{v}r")] {
                bad.push(format!("+{grow} {kw}: {got:?}"));
            }
        }
        for (id, text) in [
            ("xar", "The east wave is blocked by the failed canary."),
            ("yar", "The north wave is blocked by the failed canary."),
        ] {
            let got = shown(&tks, id, text, "2030-12-31");
            if !got.is_empty() {
                bad.push(format!("+{grow} near miss {id}: {got:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{} failures: {bad:#?}", bad.len());
}
