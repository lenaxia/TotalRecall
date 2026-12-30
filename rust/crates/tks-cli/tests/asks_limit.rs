#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_possible_truncation
)] // a test
//! Class test of `tks asks --limit N` (DECISIONS AC-4): the command lists N asks whatever the byte size of a page, the cursor it
//! prints continues after the last row it listed, and walking the pages lists every ask of `total` once. Variants: page sizes, flags,
//! short and long record texts (a long text makes the operation cut its page by bytes long before `limit`).

use std::path::Path;
use std::process::Command;

use serde_json::{Value, json};
use tks_store::{CommitmentRow, Store};

fn tks(root: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_tks"))
        .env_remove("TKS_HTTP_TOKEN")
        .env_remove("TKS_CORPUS")
        .env("TKS_SERVER", "0")
        .arg("--workspace")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

fn world(root: &Path, n: usize, long: bool) {
    let mut pol = tks_workspace::WorkspacePolicies::default();
    pol.auto_promotion.enabled = false;
    pol.owner = Some("pquell".to_string());
    let ws = tks_workspace::Workspace::create(root, Some("t"), Some(pol), None, false, None).unwrap();
    std::fs::create_dir_all(ws.corpus_dir.join("docs")).unwrap();
    std::fs::write(
        ws.corpus_dir.join("docs/w1.md"),
        "Source: meeting-summary\nSubject: Planning\nDate: 2030-03-01\n\nPerrin Quell attended.\n",
    )
    .unwrap();
    std::fs::write(
        ws.corpus_dir.join("manifest.json"),
        json!({"w1": {"file": "w1.md", "type": "NOTE", "date": "2030-03-01", "source": "w1"}}).to_string(),
    )
    .unwrap();
    let store = ws.open_store_raw(false).unwrap();
    store
        .add_entity("pquell", "Person", "Perrin Quell", &["Perrin".to_string()])
        .unwrap();
    let pad = if long {
        " together with the context of the request, the people who asked and every system it touches"
            .repeat(3)
    } else {
        String::new()
    };
    for i in 0..n {
        let due = match i % 4 {
            0 => Some("2030-02-20".to_string()),
            1 => None,
            2 => Some("2030-09-01".to_string()),
            _ => Some("2030-03-04".to_string()),
        };
        store
            .insert_commitment(&CommitmentRow {
                rec_id: format!("c{i:03}"),
                kind: "action".into(),
                text: format!("Perrin to finish step {i} of the Harrowgate move{pad}."),
                owner_surface: Some("Perrin".into()),
                owner_entity_id: Some("pquell".into()),
                subject_surface: None,
                subject_entity_id: None,
                due_raw: due.clone(),
                due,
                status: if i % 9 == 4 { "done".into() } else { "open".into() },
                source_doc: "w1".into(),
                observed_at: json!("2030-03-01"),
                quote: format!("step {i} of the Harrowgate move"),
                extractor_ver: "test".into(),
                due_basis: None,
                due_confidence: None,
                due_end: None,
            })
            .unwrap();
    }
}

#[test]
fn class_cli_limit_honored() {
    for (n, long) in [(23usize, true), (11, false), (7, true)] {
        let d = tempfile::tempdir().unwrap();
        world(d.path(), n, long);
        for flags in [vec![], vec!["--include-done"]] {
            let base = ["asks", "--as-of", "2030-03-10", "--json"];
            let all: Vec<&str> = base.iter().copied().chain(flags.iter().copied()).collect();
            let total = tks(d.path(), &[all.as_slice(), &["--limit", "200"]].concat())["total"]
                .as_u64()
                .unwrap() as usize;
            assert!(total > 0);
            for limit in [1usize, 3, 10, 25, 200] {
                let ls = limit.to_string();
                let first = tks(d.path(), &[all.as_slice(), &["--limit", &ls]].concat());
                let rows = first["asks"].as_array().unwrap();
                assert_eq!(
                    rows.len(),
                    limit.min(total),
                    "n={n} long={long} {flags:?} --limit {limit}"
                );
                assert_eq!(
                    first["next_cursor"].is_string(),
                    limit < total,
                    "the cursor says whether more remain"
                );
                if !(3..=10).contains(&limit) {
                    continue; // the walk is checked at the page sizes that cut the list into several pages
                }
                // the pages, each --limit long, list every ask once
                let mut seen: Vec<String> = Vec::new();
                let mut cur: Option<String> = None;
                loop {
                    let mut a: Vec<&str> = all.clone();
                    a.extend(["--limit", &ls]);
                    if let Some(c) = &cur {
                        a.extend(["--cursor", c.as_str()]);
                    }
                    let p = tks(d.path(), &a);
                    assert_eq!(p["total"].as_u64().unwrap() as usize, total);
                    seen.extend(
                        p["asks"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|x| x["rec_id"].as_str().unwrap().to_string()),
                    );
                    match p["next_cursor"].as_str() {
                        Some(c) => cur = Some(c.to_string()),
                        None => break,
                    }
                }
                let mut u = seen.clone();
                u.sort();
                u.dedup();
                assert_eq!(u.len(), seen.len(), "no ask twice (--limit {limit})");
                assert_eq!(seen.len(), total, "every ask of total (--limit {limit})");
            }
        }
    }
}
