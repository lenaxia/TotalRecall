//! D21 (WSC-12, WSC-13, WSC-14, WSC-17, WSC-18, WSC-19): `tks agent add` and `tks agent ingest` stored the same file differently:
//! ingest took no title and no header date, found `YYYY-MM-DD` anywhere in a file name (no digit bounds, no `YYYYMMDD`) and named
//! its sources `filename` / `mtime`; add scanned the first 15 / 40 lines for `Subject:` / `Date:` (a line deep in the body became
//! the title or the date) and an ISO date in the first 10 lines; ingest did not check front-matter flags (documents.put refused
//! them: `skipped.other`) and ended the whole run on a bad front-matter fidelity; add did not check that fidelity. The class
//! `class_add_and_ingest_store_the_same_document`: for files that differ in where each property comes from (front matter, a mail
//! or meeting header block, an ISO or compact date in the file name, a digit-run file name that is no date, only the file time,
//! `Subject:` / `Date:` lines deep in the body, a date in the first line of prose, merged flags), the document `add` stores in one
//! workspace and the one `ingest` stores in another have the same date, date source, title, flags, fidelity, key and text. A
//! front-matter value one of them refuses is refused by both: `add` errs, `ingest` counts the file `skipped.bad_front_matter`,
//! names the value and goes on with the next file.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // class tests: a test fails by panicking

use crate::add::{AddArgs, add};
use crate::client::L1;
use crate::pipeline::Pipeline;
use crate::runlog::ProgressLog;
use serde_json::{Map, Value, json};
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

fn workspace(dir: &Path) -> L1 {
    let tks = tks_sdk::Tks::create(
        dir,
        &tks_sdk::CreateOptions::default(),
        &tks_sdk::OpenOptions::default(),
    )
    .unwrap();
    L1::new(Box::new(tks), "inprocess")
}

/// 2029-08-08T12:00:00Z
const MTIME: u64 = 1_880_884_800;

fn write(dir: &Path, name: &str, text: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    let f = std::fs::File::options().write(true).open(&p).unwrap();
    f.set_modified(UNIX_EPOCH + Duration::from_secs(MTIME)).unwrap();
    p
}

fn stored(l1: &L1, doc_id: &Value) -> Map<String, Value> {
    let d = l1
        .call("documents.get", &json!({"doc_id": doc_id, "include_text": true}))
        .unwrap();
    let doc = d["document"].as_object().cloned().unwrap_or_default();
    let mut out = Map::new();
    for k in ["date", "title", "flags", "fidelity", "external_key"] {
        out.insert(k.into(), doc.get(k).cloned().unwrap_or(Value::Null));
    }
    let text = doc
        .get("text")
        .or_else(|| d.get("text"))
        .cloned()
        .unwrap_or(Value::Null);
    out.insert("text".into(), text);
    out
}

/// (file name, text, --date, --flag, expected date, expected date source, expected title). The title is the one `documents.get`
/// shows (D30: the stored title, else the first line of the file as `documents.list` shows it): add and ingest store no title for
/// a file whose first line is plain prose.
type Case = (
    &'static str,
    String,
    Option<&'static str>,
    &'static [&'static str],
    &'static str,
    &'static str,
    Value,
);

fn cases() -> Vec<Case> {
    vec![
        (
            "quarry-fm.md",
            "---\ntitle: Quarry cutover\ndate: 2030-06-03\nflags: draft\nfidelity: DESIGN_DOC\n---\nThe cutover moves to Thursday.\n".into(),
            None, &[], "2030-06-03", "front_matter", json!("Quarry cutover"),
        ),
        (
            "mail-export.eml",
            "From: Ada Brook\nSubject: Orchard API cutover\nDate: Tue, 04 Jun 2030 10:00:00 +0000\n\nAda Brook moves the cutover to Thursday.\n".into(),
            None, &[], "2030-06-04", "header", json!("Orchard API cutover"),
        ),
        (
            "kestrel.txt",
            "Subject: Kestrel sync\nMeeting date: 2031-01-20\nAttendees: Ivo Raske, Nell Varga\n\nIvo Raske owns the depot move.\n".into(),
            None, &[], "2031-01-20", "header", json!("Kestrel sync"),
        ),
        (
            "depot-2029-11-05.md",
            "# Depot plan\n\nNell Varga books the trucks by 2029-11-12.\n".into(),
            None, &[], "2029-11-05", "file_name", json!("Depot plan"),
        ),
        (
            "harbor_sync_20300412.txt",
            "Harbor sync\n\nTamsin Okoro sends the survey.\n".into(),
            None, &[], "2030-04-12", "file_name", json!("Harbor sync"),
        ),
        (
            "build-x12030-01-015.md",
            "Build notes\n\nOrla Penhale reruns the build.\n".into(),
            None, &[], "2029-08-08", "file_mtime", json!("Build notes"),
        ),
        (
            "weekly.md",
            "Weekly notes\n\nOrla Penhale reruns the build.\nQuoted mail below:\nSubject: Not the title\nDate: 2031-12-31\n".into(),
            None, &[], "2029-08-08", "file_mtime", json!("Weekly notes"),
        ),
        (
            "retro.md",
            "Retro 2030-09-09\n\nThe crew keeps the Friday demo.\n".into(),
            None, &[], "2029-08-08", "file_mtime", json!("Retro 2030-09-09"),
        ),
        (
            "flags-merge.md",
            "---\nflags: [draft, possible_hr]\n---\nSubject: Ferry booking\n\nOrla Penhale books the ferry.\n".into(),
            None, &["sensitive"], "2029-08-08", "file_mtime", json!("Ferry booking"),
        ),
        (
            "explicit-2030-02-02.md",
            "---\ndate: 2030-03-03\n---\nDate: 2030-04-04\n\nDepot review.\n".into(),
            Some("2031-05-05"), &[], "2031-05-05", "argument", json!("Depot review."),
        ),
    ]
}

#[test]
#[allow(clippy::too_many_lines)]
fn class_add_and_ingest_store_the_same_document() {
    let tmp = tempfile::tempdir().unwrap();
    let files = tmp.path().join("files");
    std::fs::create_dir_all(&files).unwrap();
    let la = workspace(&tmp.path().join("ws-add"));
    let li = workspace(&tmp.path().join("ws-ingest"));
    let log = ProgressLog::new(Some(tmp.path().join("ingest.jsonl")), None, false);
    let pipe = Pipeline::new(&li, tmp.path().join("state"), &Map::new(), &log);
    let mut errs: Vec<String> = Vec::new();
    for (name, text, date, flags, want_date, want_src, want_title) in cases() {
        let f = write(&files, name, &text);
        let ra = add(
            &la,
            &AddArgs {
                source: f.display().to_string(),
                kind: Some("note".into()),
                date: date.map(str::to_string),
                flags: flags.iter().map(|s| (*s).to_string()).collect(),
                ..Default::default()
            },
        );
        let ra = match ra {
            Ok(r) => r,
            Err(e) => {
                errs.push(format!("{name}: add refused: {e:?}"));
                continue;
            }
        };
        let fl: Vec<String> = flags.iter().map(|s| (*s).to_string()).collect();
        let ri = match pipe.ingest(&[f.display().to_string()], None, date, &fl, None) {
            Ok(r) => r,
            Err(e) => {
                errs.push(format!("{name}: ingest refused: {e:?}"));
                continue;
            }
        };
        let Some(item) = ri["items"].as_array().and_then(|a| a.first()) else {
            errs.push(format!("{name}: ingest stored nothing: {ri}"));
            continue;
        };
        let (a, i) = (stored(&la, &ra["doc_id"]), stored(&li, &item["doc_id"]));
        for (k, va) in &a {
            if i.get(k) != Some(va) {
                errs.push(format!(
                    "{name}: {k}: add {va} / ingest {}",
                    i.get(k).unwrap_or(&Value::Null)
                ));
            }
        }
        // the merged flags: `possible_hr` accepted and dropped by both (HR-0), `--flag` and the front matter both kept
        if ra["flags"] != item["flags"] {
            errs.push(format!(
                "{name}: flags add {} / ingest {}",
                ra["flags"], item["flags"]
            ));
        }
        if ra["date_source"] != item["date_source"] {
            errs.push(format!(
                "{name}: date_source add {} / ingest {}",
                ra["date_source"], item["date_source"]
            ));
        }
        if (ra["date"].clone(), ra["date_source"].clone()) != (json!(want_date), json!(want_src)) {
            errs.push(format!(
                "{name}: date {} ({}), want {want_date} ({want_src})",
                ra["date"], ra["date_source"]
            ));
        }
        if a["title"] != want_title {
            errs.push(format!("{name}: title {} want {want_title}", a["title"]));
        }
        // the title add stores: none for a file whose first line is plain prose (the view shows that line, D30)
        let head_only = [
            "harbor_sync_20300412.txt",
            "build-x12030-01-015.md",
            "weekly.md",
            "retro.md",
            "explicit-2030-02-02.md",
        ];
        let want_stored = if head_only.contains(&name) {
            Value::Null
        } else {
            want_title.clone()
        };
        if ra["title"] != want_stored {
            errs.push(format!(
                "{name}: add stored title {} want {want_stored}",
                ra["title"]
            ));
        }
    }
    // a front-matter value one of them refuses: add errs, ingest skips that file with the value named and stores the next one
    let long_key = format!("external_key: {}", "k".repeat(513));
    let bad: [(&str, String, &str); 4] = [
        (
            "bad-flag.md",
            "---\nflags: draft, urgent\n---\nNell Varga ships it.\n".into(),
            "urgent",
        ),
        (
            "bad-fidelity.md",
            "---\nfidelity: SUMMARY\n---\nNell Varga ships it.\n".into(),
            "SUMMARY",
        ),
        (
            "bad-date.md",
            "---\ndate: 2030/01/02\n---\nNell Varga ships it.\n".into(),
            "2030/01/02",
        ),
        (
            "bad-key.md",
            format!("---\n{long_key}\n---\nNell Varga ships it.\n"),
            "512",
        ),
    ];
    for (name, text, named) in &bad {
        let f = write(&files, name, text);
        let good = write(
            &files,
            &format!("ok-after-{name}"),
            "Ivo Raske owns the depot move.\n",
        );
        match add(
            &la,
            &AddArgs {
                source: f.display().to_string(),
                kind: Some("note".into()),
                ..Default::default()
            },
        ) {
            Ok(r) => errs.push(format!("{name}: add stored it: {r}")),
            Err(e) => {
                if !format!("{e:?}").contains(named) {
                    errs.push(format!("{name}: add's refusal does not name {named}: {e:?}"));
                }
            }
        }
        match pipe.ingest(
            &[f.display().to_string(), good.display().to_string()],
            None,
            None,
            &[],
            None,
        ) {
            Err(e) => errs.push(format!("{name}: ingest ended the run: {e:?}")),
            Ok(r) => {
                if r["skipped"]["bad_front_matter"] != json!(1) {
                    errs.push(format!("{name}: skipped {}", r["skipped"]));
                }
                let sk = r["skips"].as_array().cloned().unwrap_or_default();
                if !sk.iter().any(|s| {
                    s["reason"] == "bad_front_matter"
                        && s["path"].as_str().is_some_and(|p| p.ends_with(name))
                        && s["detail"].as_str().is_some_and(|d| d.contains(named))
                }) {
                    errs.push(format!("{name}: no skip naming {named}: {sk:?}"));
                }
                if r["items"].as_array().map_or(0, Vec::len) != 1 {
                    errs.push(format!("{name}: the next file was not stored: {r}"));
                }
            }
        }
    }
    // near miss: a front matter both accept (every flag, every fidelity) is stored by both
    for (n, fid) in crate::pipeline::FIDELITIES.iter().enumerate() {
        let name = format!("all-flags-{n}.md");
        let f = write(
            &files,
            &name,
            &format!("---\nflags: draft, sensitive, generated\nfidelity: {fid}\n---\nDepot review {n}.\n"),
        );
        let ra = add(
            &la,
            &AddArgs {
                source: f.display().to_string(),
                kind: Some("note".into()),
                ..Default::default()
            },
        );
        let ri = pipe.ingest(&[f.display().to_string()], None, None, &[], None);
        match (ra, ri) {
            (Ok(ra), Ok(ri)) if ri["items"].as_array().map_or(0, Vec::len) == 1 => {
                let (a, i) = (stored(&la, &ra["doc_id"]), stored(&li, &ri["items"][0]["doc_id"]));
                if a != i {
                    errs.push(format!("{name}: add {a:?} / ingest {i:?}"));
                }
            }
            other => errs.push(format!("{name}: {other:?}")),
        }
    }
    assert!(errs.is_empty(), "{} finding(s):\n{}", errs.len(), errs.join("\n"));
}
