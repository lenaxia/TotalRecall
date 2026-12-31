//! D34 (WP07), class `class_redo_supersedes_the_earlier_answer`: a same-revision redo (`tks passes redo`, `tks agent redo`) reopens
//! the SAME work item (its id has no redo generation). When the new answer is accepted, every earlier accepted response of that item
//! is superseded (`accepted = 0`, issue `superseded` naming the redo file and the new response), the passes state holds the new
//! answer, and the next reconcile + apply leaves nothing of the superseded answer applied (its staged fact closed as replaced, its
//! unresolved mentions gone). Near-misses: a redo with no new answer yet keeps the old answer accepted; an item answered once has
//! one accepted row and no `superseded` issue. Variants: the step (pass1, pass2 of each chunk, pass3), the document kind, two redos
//! in a row, the CLI path under `leases: on`, `tks agent redo` (the stamp removed as well), and a crash between the new answer's files and its row (the same lease's retry records
//! it and supersedes the old one).

use serde_json::{Value, json};
use std::sync::Arc;
use tks_store::{OpenMode, SqliteStore, Store, row_i64, row_str};
use tks_tasks::session::Session;
use tks_tasks::{PassConfig, Tasks};
use tks_workspace::{SettableClock, Workspace, parse_iso};

fn cfg() -> PassConfig {
    PassConfig {
        chunk_target: 300,
        chunk_hard_max: 600,
        min_chunk: 80,
        table_row_group: 3,
        relations: 0,
        review: 1, // the review step (pass 3) is one of the variants
        ..PassConfig::default()
    }
}

fn doc_text(kind: &str, n: usize) -> String {
    let who = ["Marit", "Oskar", "Leilani", "Dov", "Anouk", "Tariq"];
    let a = who[n % who.len()];
    let b = who[(n + 2) % who.len()];
    let c = who[(n + 4) % who.len()];
    let (title, place) = match kind {
        "mail" => ("Re: kiln intake handover", "the kiln mailbox"),
        "ticket" => ("TCK-8820 kiln sensor drift", "the sensor queue"),
        "design" => ("Design: kiln ledger split", "the kiln ledger"),
        _ => ("Kiln weekly sync notes", "the kiln room"),
    };
    format!(
        "# {title}\n\n## Intake\n\n{a} will move {place} to the east bench by 2029-05-{d1:02}. The current bench stays read-only until then. \
         {b} will check the hose labels on the east bench.\n\nThe group agreed that the old bench keeps its alarms for one more week.\n\n\
         ## Follow-up\n\n{c} will write the kiln runbook for {place} by 2029-08-{d2:02}. Nobody else owns a task in this part. \
         {a} will tell the late shift once the runbook exists.\n\nThe next review of {place} is set for the first Monday of the month.\n",
        d1 = 10 + n,
        d2 = 12 + n,
    )
}

struct Fx {
    _tmp: tempfile::TempDir,
    ws: Workspace,
    clock: SettableClock,
    store: SqliteStore,
}

impl Fx {
    fn new(kind: &str, n: usize, leases_on: bool) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        let c = root.join("corpus");
        std::fs::create_dir_all(c.join("docs")).unwrap();
        std::fs::write(c.join("docs").join("kiln.md"), doc_text(kind, n)).unwrap();
        std::fs::write(
            c.join("manifest.json"),
            json!({"kiln": {"file": "kiln.md", "type": "NOTE", "date": "2029-04-02"}}).to_string(),
        )
        .unwrap();
        let clock = SettableClock::at(parse_iso("2029-04-03T08:00:00Z").unwrap());
        let mut ws = Workspace::at(root.join("t.db"), &c, Some(root.clone()), Some("corpus"));
        ws.policies.lease.independent_review = false;
        ws.policies.auto_promotion.enabled = false;
        if leases_on {
            ws.policies.leases = "on".into();
        }
        let ws = ws.with_clock(Arc::new(clock.clone()));
        let store = SqliteStore::open(&ws.db_path, OpenMode::ReadWrite, &ws.now_iso()).unwrap();
        Self {
            _tmp: tmp,
            ws,
            clock,
            store,
        }
    }

    fn t(&self) -> Tasks<'_> {
        Tasks::new(&self.store, &self.ws, cfg()).unwrap()
    }

    fn tick(&self) {
        self.clock.advance(7);
    }

    fn sess(&self) -> Session<'_> {
        self.t().session("kiln").unwrap()
    }

    /// Lease the current step to `who`, answer it with `variant`: the submit's answer.
    fn answer_next(&self, who: &str, variant: u8) -> Value {
        self.tick();
        let t = self.t();
        let n = t.next(&json!(who), None, Some("kiln"), 1, Some(600)).unwrap();
        let item = n["items"][0].clone();
        assert!(item.is_object(), "nothing to answer: {n}");
        let a = answer_for(&self.sess(), &item, variant);
        self.tick();
        t.submit(
            item["work_item_id"].as_str().unwrap(),
            item["lease"]["lease_id"].as_str().unwrap(),
            &a,
            None,
            None,
        )
        .unwrap()
    }

    /// Answer every step (variant 0 for all but `special`, which gets `variant`), by `who`.
    fn answer_all(&self, who: &str, special: &str, variant: u8) {
        loop {
            let cur = self.sess().step(true, "all").unwrap();
            if !cur.is_work() {
                return;
            }
            let r = self.answer_next(who, if cur.key() == special { variant } else { 0 });
            assert_eq!(r["accepted"], true, "{}: {r}", cur.key());
        }
    }

    fn redo(&self, step: &str) -> Value {
        self.tick();
        let s = self.sess();
        let (stage, cid) =
            tks_tasks::redo::parse_step_spec(Some(step), None, None, &s.chunk_ids().unwrap()).unwrap();
        tks_tasks::redo::redo_step(&s, &stage, cid.as_deref(), &self.ws.now_iso()).unwrap()
    }

    fn reconcile(&self) {
        crate::reconcile::reconcile_and_apply_with(
            &self.ws,
            &self.store,
            Some(&["kiln".to_string()]),
            false,
            &cfg(),
        )
        .unwrap();
    }

    fn item_of(&self, step: &str) -> String {
        let rows = self
            .store
            .query(
                "SELECT work_item_id, inputs FROM work_items WHERE doc_id='kiln'",
                &[],
            )
            .unwrap();
        rows.iter()
            .find(|r| {
                let i: Value =
                    serde_json::from_str(row_str(r, "inputs").unwrap_or("{}")).unwrap_or(Value::Null);
                tks_tasks::session::step_key(i["stage"].as_str().unwrap_or_default(), i["chunk"].as_str())
                    == step
            })
            .and_then(|r| row_str(r, "work_item_id").map(str::to_string))
            .unwrap_or_default()
    }

    fn responses(&self, wid: &str) -> Vec<tks_store::Row> {
        self.store
            .query(
                "SELECT response_id, worker_id, accepted, issues FROM work_item_responses WHERE work_item_id=? ORDER BY attempt",
                &[json!(wid)],
            )
            .unwrap()
    }

    /// Who the passes state says answered `step`.
    fn by(&self, step: &str) -> Option<String> {
        let s = self.sess();
        match step.split_once(':') {
            None => tks_tasks::json::read_json(&s.p(&["labels.json"]))
                .and_then(|l| l["pass1"].as_str().map(str::to_string)),
            Some((stage, c)) => s
                .load_resp(stage, c)
                .and_then(|e| e["by"].as_str().map(str::to_string)),
        }
    }

    fn open_staged_subjects(&self) -> Vec<String> {
        self.store
            .query(
                "SELECT subject_surface s FROM staged_facts WHERE doc_id='kiln' AND status='open' ORDER BY 1",
                &[],
            )
            .unwrap()
            .iter()
            .filter_map(|r| row_str(r, "s").map(str::to_string))
            .collect()
    }

    fn unresolved(&self) -> Vec<String> {
        self.store
            .query(
                "SELECT surface FROM unresolved_mentions WHERE doc='kiln' ORDER BY 1",
                &[],
            )
            .unwrap()
            .iter()
            .filter_map(|r| row_str(r, "surface").map(str::to_string))
            .collect()
    }
}

fn will_sentences(text: &str) -> Vec<String> {
    text.split(['\n', '.'])
        .map(str::trim)
        .filter(|s| s.contains(" will "))
        .map(str::to_string)
        .collect()
}

/// variant 0: every commitment of the chunk; 1: the first only; 2: the first plus a staged status fact and an unresolved mention.
fn answer(sess: &Session<'_>, stage: &str, chunk: Option<&str>, variant: u8) -> Value {
    if stage == "pass1" {
        let purpose = if variant == 0 {
            "Records who moves the kiln benches."
        } else {
            "Records the kiln bench moves and runbook."
        };
        return json!({
            "category": "kiln work notes", "category_type": "meeting_notes", "purpose": purpose,
            "topics": [{"name": "kiln benches", "chunks": sess.chunk_ids().unwrap()}], "key_terms": [],
            "expected_item_kinds": [{"kind": "actions", "min": 0, "max": 9}], "reading_notes": "", "suggested_chunking": [],
        });
    }
    let ch = sess.chunk(chunk.unwrap_or_default()).unwrap();
    let text = sess.ctext(&ch);
    let sents = will_sentences(&text);
    let mut recs: Vec<Value> = Vec::new();
    if stage == "pass2" {
        for (i, q) in sents.iter().enumerate() {
            if variant != 0 && i > 0 {
                break;
            }
            let owner = q.split(' ').next().unwrap_or_default().to_string();
            recs.push(json!({"kind": "action", "text": q, "owner": owner, "due": null, "due_raw": null, "status": "open",
                             "quote": q, "subject": null}));
        }
    }
    let mut out =
        json!({"facts": [], "records": recs, "entities": [], "new_terms": [], "unresolved_mentions": []});
    if stage == "pass2"
        && variant == 2
        && let Some(q) = sents.first()
    {
        out["facts"] = json!([{"subject": "kiln runbook draft", "subject_type_guess": "Project", "predicate": "status",
            "object": "planned", "object_kind": "value", "qualifiers": {}, "assertion_mode": "OBSERVATION",
            "time_resolution": "DEFAULTED_TO_OBSERVED", "valid_from": "2029-04-02", "supersedes": null, "quote": q}]);
        out["unresolved_mentions"] = json!(["late shift rota"]);
    }
    if stage == "pass3"
        || out["records"].as_array().is_none_or(Vec::is_empty)
            && out["facts"].as_array().is_none_or(Vec::is_empty)
    {
        out["paragraphs_checked"] = json!(tks_tasks::validate::paragraph_count(sess, &ch));
        if out["records"].as_array().is_none_or(Vec::is_empty) {
            out["nothing_missing"] = json!(true);
        }
    }
    out
}

fn answer_for(sess: &Session<'_>, item: &Value, variant: u8) -> Value {
    answer(
        sess,
        item["inputs"]["stage"].as_str().unwrap_or_default(),
        item["inputs"]["chunk"].as_str(),
        variant,
    )
}

fn issues(r: &tks_store::Row) -> Vec<Value> {
    serde_json::from_str::<Value>(row_str(r, "issues").unwrap_or("[]"))
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
}

/// The rows of `step`'s item: exactly one accepted, by `who` and equal to the passes state's answerer; each earlier one superseded
/// by the response after it, naming a redo file.
fn check_rows(fx: &Fx, name: &str, step: &str, who: &str, superseded: usize, bad: &mut Vec<String>) {
    let wid = fx.item_of(step);
    let rows = fx.responses(&wid);
    let acc: Vec<&tks_store::Row> = rows
        .iter()
        .filter(|r| row_i64(r, "accepted") == Some(1))
        .collect();
    if acc.len() != 1 || row_str(acc[0], "worker_id") != Some(who) {
        bad.push(format!(
            "{name}: {step} has {} accepted responses ({:?}), expected 1 by {who}",
            acc.len(),
            acc.iter().map(|r| row_str(r, "worker_id")).collect::<Vec<_>>()
        ));
    }
    if fx.by(step).as_deref() != Some(who) {
        bad.push(format!(
            "{name}: the passes state of {step} holds {:?}'s answer, not {who}'s",
            fx.by(step)
        ));
    }
    let sup: Vec<&tks_store::Row> = rows
        .iter()
        .filter(|r| issues(r).iter().any(|i| i["code"] == "superseded"))
        .collect();
    if sup.len() != superseded {
        bad.push(format!(
            "{name}: {step} has {} superseded responses, expected {superseded}",
            sup.len()
        ));
    }
    let ids: Vec<&str> = rows.iter().filter_map(|r| row_str(r, "response_id")).collect();
    for r in &sup {
        let is = issues(r);
        let i = is.iter().find(|i| i["code"] == "superseded").unwrap();
        let me = row_str(r, "response_id").unwrap_or_default();
        let after = ids
            .iter()
            .position(|x| *x == me)
            .and_then(|p| ids.get(p + 1))
            .copied()
            .unwrap_or_default();
        if row_i64(r, "accepted") != Some(0)
            || i["superseded_by"] != after
            || !i["redo_file"].as_str().is_some_and(|f| f.starts_with("redo/"))
            || !i["message"]
                .as_str()
                .is_some_and(|m| m.contains(after) && m.contains("redo/"))
        {
            bad.push(format!(
                "{name}: {me} superseded wrongly: accepted {:?}, issue {i}, next response {after}",
                row_i64(r, "accepted")
            ));
        }
    }
}

#[test]
#[allow(clippy::too_many_lines, clippy::many_single_char_names)] // eleven scripted variants with their checks
fn class_redo_supersedes_the_earlier_answer() {
    let mut bad: Vec<String> = Vec::new();
    // 1-5: answer (the step's answer has a fact and a mention), redo, answer again without them, reconcile
    for (n, (kind, step)) in [
        ("meeting", "pass2:c001"),
        ("mail", "pass2:c002"),
        ("ticket", "pass1"),
        ("design", "pass3:c001"),
        ("meeting", "pass3:c002"),
    ]
    .iter()
    .enumerate()
    {
        let name = format!("{kind} {step}");
        let fx = Fx::new(kind, n, false);
        let first = if step.starts_with("pass2") { 2 } else { 0 };
        fx.answer_all("x1", step, first);
        fx.reconcile();
        if step.starts_with("pass2") && (fx.open_staged_subjects().is_empty() || fx.unresolved().is_empty()) {
            bad.push(format!(
                "{name}: the first answer's fact or mention was not applied (fixture): {:?} {:?}",
                fx.open_staged_subjects(),
                fx.unresolved()
            ));
        }
        fx.redo(step);
        fx.answer_all("w4", step, 1);
        fx.reconcile();
        check_rows(&fx, &name, step, "w4", 1, &mut bad);
        if !fx.open_staged_subjects().is_empty() {
            bad.push(format!(
                "{name}: staged facts of the superseded answer are still open: {:?}",
                fx.open_staged_subjects()
            ));
        }
        if fx.unresolved().iter().any(|u| u == "late shift rota") {
            bad.push(format!(
                "{name}: the superseded answer's unresolved mention is still applied: {:?}",
                fx.unresolved()
            ));
        }
        // every other item: one accepted answer, none superseded
        let multi = fx
            .store
            .query(
                "SELECT work_item_id, SUM(accepted) n FROM work_item_responses GROUP BY work_item_id HAVING n<>1",
                &[],
            )
            .unwrap();
        if !multi.is_empty() {
            bad.push(format!(
                "{name}: items without exactly one accepted response: {multi:?}"
            ));
        }
    }
    // 6: as `tks agent redo` (RP-2): the redo also removes the reconcile stamp; the next reconcile still closes the old answer's fact
    {
        let fx = Fx::new("ticket", 11, false);
        fx.answer_all("x1", "pass2:c002", 2);
        fx.reconcile();
        fx.redo("pass2:c002");
        let p = fx.sess().p(&["reconciled.json"]);
        let mut rec: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        if rec
            .as_object_mut()
            .and_then(|m| m.shift_remove("input_digest"))
            .is_none()
        {
            bad.push("agent redo: the first reconcile left no stamp (fixture)".into());
        }
        std::fs::write(&p, rec.to_string()).unwrap();
        fx.answer_all("w4", "pass2:c002", 1);
        fx.reconcile();
        check_rows(&fx, "agent redo (stamp removed)", "pass2:c002", "w4", 1, &mut bad);
        if !fx.open_staged_subjects().is_empty() || fx.unresolved().iter().any(|u| u == "late shift rota") {
            bad.push(format!(
                "agent redo (stamp removed): the superseded answer is still applied: {:?} {:?}",
                fx.open_staged_subjects(),
                fx.unresolved()
            ));
        }
    }
    // 6 near-miss: a redo, the step leased again, no new answer yet: the old answer stays accepted, nothing superseded
    {
        let fx = Fx::new("mail", 6, false);
        fx.answer_all("x1", "", 0);
        fx.redo("pass2:c001");
        fx.tick();
        let n = fx
            .t()
            .next(&json!("w4"), None, Some("kiln"), 1, Some(600))
            .unwrap();
        if n["items"][0]["inputs"]["chunk"] != "c001" {
            bad.push(format!(
                "near-miss redo without answer: the reopened step was not served: {n}"
            ));
        }
        let rows = fx.responses(&fx.item_of("pass2:c001"));
        let acc = rows.iter().filter(|r| row_i64(r, "accepted") == Some(1)).count();
        let sup = rows
            .iter()
            .filter(|r| issues(r).iter().any(|i| i["code"] == "superseded"))
            .count();
        if acc != 1 || sup != 0 {
            bad.push(format!(
                "near-miss redo without answer: {acc} accepted, {sup} superseded (expected 1, 0)"
            ));
        }
        // a rejected new answer does not supersede either
        let item = n["items"][0].clone();
        let r = fx
            .t()
            .submit(item["work_item_id"].as_str().unwrap(), item["lease"]["lease_id"].as_str().unwrap(),
                &json!({"facts": [], "records": [{"kind": "action", "text": "x", "owner": null, "due": null, "status": "open",
                    "quote": "a sentence that is nowhere in the kiln notes"}], "new_terms": []}), None, None)
            .unwrap();
        let rows = fx.responses(&fx.item_of("pass2:c001"));
        if r["accepted"] != false
            || rows.iter().filter(|r| row_i64(r, "accepted") == Some(1)).count() != 1
            || rows
                .iter()
                .any(|r| issues(r).iter().any(|i| i["code"] == "superseded"))
        {
            bad.push(format!("near-miss rejected new answer: {r} / {rows:?}"));
        }
    }
    // 7 near-miss: answered once, no redo: one accepted response per item, no superseded issue
    {
        let fx = Fx::new("ticket", 7, false);
        fx.answer_all("x1", "", 0);
        let sup = fx
            .store
            .query(
                "SELECT COUNT(*) n FROM work_item_responses WHERE issues LIKE '%superseded%'",
                &[],
            )
            .unwrap();
        let multi = fx
            .store
            .query(
                "SELECT work_item_id FROM work_item_responses GROUP BY work_item_id HAVING SUM(accepted)<>1",
                &[],
            )
            .unwrap();
        if row_i64(&sup[0], "n") != Some(0) || !multi.is_empty() {
            bad.push(format!(
                "near-miss no redo: superseded {:?}, items {multi:?}",
                row_i64(&sup[0], "n")
            ));
        }
    }
    // 8: two redos in a row (x1 -> w4 -> w5): one accepted, two superseded, each by the response after it
    {
        let fx = Fx::new("design", 8, false);
        fx.answer_all("x1", "pass2:c002", 2);
        fx.reconcile();
        fx.redo("pass2:c002");
        fx.answer_all("w4", "pass2:c002", 1);
        fx.redo("pass2:c002");
        fx.answer_all("w5", "pass2:c002", 0);
        fx.reconcile();
        check_rows(&fx, "two redos", "pass2:c002", "w5", 2, &mut bad);
        if !fx.open_staged_subjects().is_empty() || fx.unresolved().iter().any(|u| u == "late shift rota") {
            bad.push(format!(
                "two redos: {:?} {:?}",
                fx.open_staged_subjects(),
                fx.unresolved()
            ));
        }
    }
    // 9: the CLI path under `leases: on` (passes next / submit): the CLI's accepted answer supersedes the earlier one
    {
        let fx = Fx::new("meeting", 9, true);
        fx.answer_all("x1", "", 0);
        fx.redo("pass2:c001");
        fx.tick();
        let t = fx.t();
        let s = fx.sess();
        let step = s.step(true, "all").unwrap();
        let held = t
            .cli_acquire(&s, &step, "all", "cli-w")
            .and_then(|_| t.cli_before_submit(&s, "all", "cli-w"));
        match held {
            Ok(Some(h)) => {
                let a = answer(&s, "pass2", Some("c001"), 1);
                let r = tks_tasks::submit::submit(
                    &s,
                    &a,
                    false,
                    false,
                    "all",
                    Some("cli-w"),
                    None,
                    &fx.ws.now_iso(),
                    &fx.ws.corpus_dir,
                )
                .unwrap();
                t.cli_after_submit(&h, r.ok, &r.errors, &a, "cli-w").unwrap();
                check_rows(&fx, "cli path", "pass2:c001", "cli-w", 1, &mut bad);
            }
            other => bad.push(format!("cli path: no lease: {other:?}")),
        }
    }
    // 10: a crash after the new answer's files and before its row: the same lease's retry records it and supersedes the old one
    {
        let fx = Fx::new("mail", 10, false);
        fx.answer_all("x1", "", 0);
        fx.redo("pass2:c002");
        fx.tick();
        let t = fx.t();
        let n = t.next(&json!("w4"), None, Some("kiln"), 1, Some(600)).unwrap();
        let item = n["items"][0].clone();
        let s = fx.sess();
        let a = answer_for(&s, &item, 1);
        fx.tick();
        let r = tks_tasks::submit::submit(
            &s,
            &a,
            false,
            false,
            "all",
            Some("w4"),
            None,
            &fx.ws.now_iso(),
            &fx.ws.corpus_dir,
        )
        .unwrap();
        assert!(r.ok, "{:?}", r.errors);
        fx.tick();
        let e = t.submit(
            item["work_item_id"].as_str().unwrap(),
            item["lease"]["lease_id"].as_str().unwrap(),
            &a,
            None,
            None,
        );
        if e.as_ref()
            .map_or_else(|x| x.code, |_| tks_core::ErrorCode::Internal)
            != tks_core::ErrorCode::WorkItemState
        {
            bad.push(format!("crash retry: {e:?}"));
        }
        check_rows(&fx, "crash after redo", "pass2:c002", "w4", 1, &mut bad);
    }
    assert!(bad.is_empty(), "{} findings:\n{}", bad.len(), bad.join("\n"));
}
