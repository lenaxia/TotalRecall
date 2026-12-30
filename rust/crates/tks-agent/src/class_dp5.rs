//! Class test of dup-precision DP-5 (rederive-drift recommendation): the daily's fix step (`postpass::fixes`) compares the run's rows
//! with every visible row of the workspace, keeps the pairs that touch a run document, and repeats plan + apply until nothing is
//! planned. An earlier document restated by a run document is hidden though the two were never in one run; a pair of two documents
//! outside the run is left for its own run; two run documents restating each other are found as before. Mail / ticket / chat x the
//! restatement older or newer than the run document x 0 / 5 / 30 unrelated documents. Invented names, 2030.
#![allow(clippy::unwrap_used, clippy::too_many_lines)] // class tests

use std::path::Path;

use serde_json::{Map, Value, json};
use tks_store::Store;

fn add_doc(root: &Path, doc: &str, title: &str, text: &str) {
    let docs = root.join("docs");
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::write(docs.join(format!("{doc}.md")), text).unwrap();
    let p = root.join("manifest.json");
    let mut m: Map<String, Value> = std::fs::read_to_string(&p)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    m.insert(
        doc.into(),
        json!({"file": format!("{doc}.md"), "date": "2030-06-03", "title": title}),
    );
    std::fs::write(&p, Value::Object(m).to_string()).unwrap();
}

fn body(form: usize, i: usize, line: &str) -> (String, String) {
    match form {
        0 => (
            format!("Orrin rota {i}"),
            format!("Source: email\nSubject: Orrin rota {i}\nFrom: ymarr\nDate: 2030-06-03\n\n{line}\n"),
        ),
        1 => (
            format!("Orrin rota {i}"),
            format!(
                "Source: ticket\nId: 6e0{i:03}a1b-0000-4000-8000-000000000000\nSubject: Orrin rota {i}\nDate: 2030-06-03\n\n{line}\n"
            ),
        ),
        _ => (
            format!("#orrin-rota-{i}: conversation"),
            format!(
                "Source: slack\nSubject: #orrin-rota-{i}: conversation\nDate: 2030-06-03\n\n--- ymarr @ 2030-06-03T10:00:00Z\n{line}\n"
            ),
        ),
    }
}

fn flags(st: &dyn Store, rid: &str) -> String {
    st.query("SELECT flags FROM commitments WHERE rec_id=?", &[json!(rid)])
        .unwrap()
        .first()
        .and_then(|r| r.get("flags").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default()
}

#[test]
fn class_dp5_daily_fix_reaches_every_earlier_restatement() {
    let line = "Swap the Kestrel pager rota with the Saltreed desk before the holiday freeze starts.";
    let text = "Swap the pager rota with the other desk before the holiday freeze starts.";
    for form in 0..3 {
        for grow in [0, 5, 30] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().to_path_buf();
            let mut pol = tks_workspace::WorkspacePolicies::default();
            pol.auto_promotion.enabled = false;
            let ws =
                tks_workspace::Workspace::create(&root, Some("t"), Some(pol), None, false, None).unwrap();
            let root = ws.corpus_dir.clone();
            // old0 (earlier, outside the run) restated by run0; run1 restated later by new1 (outside the run); out0 and out1 restate
            // each other, neither in the run; run2 and run3 (both in the run) restate each other
            let docs = ["old0", "run0", "run1", "new1", "out0", "out1", "run2", "run3"];
            for (i, d) in docs.iter().enumerate() {
                let (t, b) = body(form, i, line);
                add_doc(&root, d, &t, &b);
            }
            for j in 0..grow {
                add_doc(
                    &root,
                    &format!("x{j}"),
                    &format!("Kettle rota {j}"),
                    &format!("Subject: Kettle rota {j}\n\nThe kettle {j} needs descaling.\n"),
                );
            }
            let st = ws.open_store_raw(false).unwrap();
            let pairs = [
                ("old0", "run0", "amber"),
                ("run1", "new1", "birch"),
                ("out0", "out1", "cedar"),
                ("run2", "run3", "willow"),
            ];
            for (a, b, w) in pairs {
                for (j, d) in [a, b].iter().enumerate() {
                    st.execute(
                        "INSERT INTO commitments (rec_id, kind, text, status, source_doc, observed_at, quote, extractor_ver) \
                         VALUES (?,?,?,?,?,?,?,?)",
                        &[
                            json!(format!("{d}r")),
                            json!("action"),
                            json!(format!("{text} Use the {w} handover sheet for it.")),
                            json!("open"),
                            json!(d),
                            json!(format!("2030-06-{:02}T00:00:00Z", 1 + j)),
                            json!(format!("{line} Use the {w} handover sheet.")),
                            json!("t"),
                        ],
                    )
                    .unwrap();
                }
            }
            drop(st);
            let run: Vec<String> = ["run0", "run1", "run2", "run3"]
                .iter()
                .map(|x| (*x).to_string())
                .collect();
            let rd = dir.path().join("run");
            let out = crate::postpass::fixes(&ws.root.clone().unwrap(), &run, &rd);
            let st = ws.open_store_raw(false).unwrap();
            let name = format!("form {form} +{grow}: {out}");
            assert!(
                flags(&st, "old0r").contains("duplicate"),
                "{name}: the earlier restated row shown"
            );
            assert!(!flags(&st, "run0r").contains("duplicate"), "{name}");
            assert!(
                flags(&st, "run1r").contains("duplicate"),
                "{name}: the run row restated later shown"
            );
            assert!(!flags(&st, "new1r").contains("duplicate"), "{name}");
            assert!(
                !flags(&st, "out0r").contains("duplicate") && !flags(&st, "out1r").contains("duplicate"),
                "{name}: pair outside the run planned"
            );
            assert!(
                flags(&st, "run2r").contains("duplicate") && !flags(&st, "run3r").contains("duplicate"),
                "{name}: run pair"
            );
            drop(st);
            // the step is a fixed point: run again, nothing planned
            let again = crate::postpass::fixes(&ws.root.clone().unwrap(), &run, &rd);
            assert_eq!(again["corrections"], json!(0), "{name}: {again}");
        }
    }
}
