//! Class-level regression tests for the design-document drop folder (DECISIONS BR-1): class `class_br_drop_folder_design_doc_is_offered_once`.
//! A design document the owner saves into the folder is listed once after its change, becomes one `design_doc` with the doc URL as
//! its external key (the next revision of a known design document when its header names the id), and every near-miss (a path, a dot
//! file, another file kind, a symlink, a file over the size limit, an old file, a known unchanged revision, an excluded topic) is
//! dropped with a count and never read past its header. Corpus growth: unrelated old files in the folder change nothing.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::format_push_string
)] // class tests: a test fails by panicking; tables and generated text

use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::inbox;
use crate::make_doc;

fn tmpdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "tks-inbox-{tag}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn put(dir: &Path, name: &str, text: &str, mtime: SystemTime) {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&p)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
}

fn at(day: &str) -> SystemTime {
    let s = crate::chatkey::secs_of_iso(day).unwrap();
    SystemTime::UNIX_EPOCH + Duration::from_secs(u64::try_from(s).unwrap())
}

fn rules() -> make_doc::Excludes {
    make_doc::parse_excludes(&json!({"topics": {"moonlight": "(?i)project moonlight"}})).unwrap()
}

/// (file name, text, header url, expected title, expected Pacific date)
fn variants() -> Vec<(
    &'static str,
    String,
    Option<&'static str>,
    &'static str,
    &'static str,
)> {
    vec![
        (
            "orbit-plan.md",
            "Url: https://docs.example.test/d/AbCdEfGh1234\nTitle: Orbit Relay Plan\n\n# Orbit Relay Plan\nWe will move the relay to Zephyr by 2030-03-01.\n".into(),
            Some("https://docs.example.test/d/AbCdEfGh1234"),
            "Orbit Relay Plan",
            "2030-02-14",
        ),
        (
            "Kestrel_Design_v2.html",
            "<html><head><title>Kestrel Ingest Design</title></head><body><h1>Kestrel</h1><table><tr><td>Owner</td><td>Priya Vale</td></tr></table></body></html>".into(),
            None,
            "Kestrel Ingest Design",
            "2030-02-14",
        ),
        (
            "notes-2031.txt",
            "Ledger cleanup notes\nIvo Marsh owns the backfill; due 2031-01-09.\n".into(),
            None,
            "notes-2031",
            "2030-02-14",
        ),
        (
            "quartz-rollout.markdown",
            "From: tamsin\nUpdated: 2029-11-30T23:30:00Z\n\n## Quartz rollout\n| step | owner |\n|---|---|\n| canary | Odile Brann |\n".into(),
            None,
            "Quartz rollout",
            "2029-11-30",
        ),
        (
            "heron.md",
            "url: https://docs.example.test/d/Heron0000001\ndate: 2030-07-04\n\nHeron migration: no heading, prose only. Bram Quill reviews.\n".into(),
            Some("https://docs.example.test/d/Heron0000001"),
            "heron",
            "2030-07-04",
        ),
        (
            "ledger-store-form.md",
            "Source: design\nId: ZzTop0000001\nSubject: Ledger Store Form\nFrom: mira\nDate: 2030-03-03\n\nCyrus Lorne keeps the ledger.\n".into(),
            None,
            "Ledger Store Form",
            "2030-03-03",
        ),
        (
            "LYNX.HTM",
            "<p>Lynx capacity review, Wren Adair to confirm the 2030-05 quota.</p>".into(),
            None,
            "LYNX",
            "2030-02-14",
        ),
    ]
}

#[test]
fn class_br_drop_folder_design_doc_is_offered_once() {
    for growth in [0usize, 25] {
        let dir = tmpdir(&format!("pos{growth}"));
        let src = json!({"design_inbox": dir.to_string_lossy(), "owner_login": "mira"});
        // the documents changed on 2030-02-15 02:00Z (2030-02-14 Pacific)
        for (name, text, ..) in variants() {
            put(&dir, name, &text, at("2030-02-15T02:00:00Z"));
        }
        for i in 0..growth {
            put(
                &dir,
                &format!("old-{i:02}.md"),
                &format!("# Old {i}\nunrelated text {i}\n"),
                at("2029-01-01T00:00:00Z"),
            );
        }
        let since = "2029-06-01T00:00:00Z";
        // listing time is max(mtime, ctime): the growth files' mtime is 2029-01-01, their ctime the test's own clock (before 2029),
        // so they are before the window; the documents' 2030 mtime is after it
        let got = inbox::list(
            &src,
            &json!({"name": "design"}),
            Some(&rules()),
            since,
            &json!({}),
            0,
        )
        .unwrap();
        let keys: Vec<String> = got["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["key"].as_str().unwrap().to_string())
            .collect();
        for (name, ..) in variants() {
            assert!(
                keys.contains(&name.to_string()),
                "{name} listed (growth {growth})"
            );
        }
        for (name, text, url, title, date) in variants() {
            let meta = inbox::meta_for(&src, &json!({}), name).unwrap();
            assert_eq!(meta["kind"], "design_doc");
            let want_key = url.map_or_else(|| format!("inbox:design/{name}"), str::to_string);
            assert_eq!(meta["external_key"], json!(want_key), "{name}");
            let doc = make_doc::build_document(&meta, Some(&rules()), Some(&json!({}))).unwrap();
            assert!(doc["excluded"].is_null(), "{name}");
            assert_eq!(doc["front"]["title"], json!(title), "{name}");
            assert_eq!(doc["front"]["date"], json!(date), "{name}");
            assert_eq!(doc["front"]["fidelity"], "DESIGN_DOC");
            assert_eq!(doc["front"]["external_key"], json!(want_key));
            // the body arrives, the header lines do not repeat as body text
            let t = doc["text"].as_str().unwrap();
            let probe = match name {
                "orbit-plan.md" => "move the relay to Zephyr",
                "Kestrel_Design_v2.html" => "Priya Vale",
                "notes-2031.txt" => "Ivo Marsh owns the backfill",
                "quartz-rollout.markdown" => "Odile Brann",
                "heron.md" => "Bram Quill reviews",
                "ledger-store-form.md" => "Cyrus Lorne keeps the ledger",
                _ => "Wren Adair",
            };
            assert!(t.contains(probe), "{name}: {probe}");
            assert!(!text.is_empty() && !t.contains("\nTitle: Orbit"), "{name}");
            assert!(!t.contains("Updated: 2029"), "{name}");
            if name == "ledger-store-form.md" {
                // the store's own header form round-trips: the same header lines, the body once
                assert!(t.starts_with("Source: design\nId: ZzTop0000001\nSubject: Ledger Store Form\nFrom: mira\nDate: 2030-03-03\n"), "{t}");
                assert_eq!(t.matches("Subject:").count(), 1);
            }
        }
        // a later run (decided candidates are the daily's LV-3; here the source window moves past the change): nothing is offered
        let later = inbox::list(
            &src,
            &json!({"name": "design"}),
            Some(&rules()),
            "2099-01-01T00:00:00Z",
            &json!({}),
            0,
        )
        .unwrap();
        assert_eq!(later["candidates"], json!([]));
        assert_eq!(
            later["dropped"]["before_window"],
            json!(variants().len() + growth)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn class_br_drop_folder_revision_of_a_known_design_doc() {
    // Id names an earlier design document: the file is the next revision of it (its stored external key), and an older text is
    // known_unchanged
    for (i, (id, ek, stored)) in [
        ("Q7mZx2Lk9PaB", "bu-q7mzx2lk9pab", "2030-01-10"),
        ("tR4nS1tVvYc0", "bu-tr4ns1tvvyc0", "2029-12-01"),
        ("A1b2C3d4E5f6G", "bu-a1b2c3d4e5f6g", "2031-03-03"),
    ]
    .into_iter()
    .enumerate()
    {
        let dir = tmpdir(&format!("rev{i}"));
        let src = json!({"design_inbox": dir.to_string_lossy()});
        let known = json!({id: {"doc_id": ek, "external_key": ek, "date": stored, "modified": stored, "source": "design"}});
        put(
            &dir,
            "newer.md",
            &format!("Id: {id}\nUpdated: 2031-06-01T17:00:00Z\n\n# Rev\nnew text\n"),
            at("2031-06-01T17:00:00Z"),
        );
        put(
            &dir,
            "older.md",
            &format!("Id: {id}\nUpdated: 2029-01-02T17:00:00Z\n\n# Rev\nold text\n"),
            at("2029-01-02T17:00:00Z"),
        );
        let got = inbox::list(
            &src,
            &json!({"name": "design"}),
            None,
            "2020-01-01T00:00:00Z",
            &known,
            0,
        )
        .unwrap();
        let keys: Vec<&str> = got["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["key"].as_str().unwrap())
            .collect();
        let newer_is_later = "2031-06-01" >= stored;
        assert_eq!(keys.contains(&"newer.md"), newer_is_later, "{id}");
        assert!(!keys.contains(&"older.md"), "{id}");
        assert_eq!(got["dropped"]["known_unchanged"], 1, "{id}");
        if newer_is_later {
            let meta = inbox::meta_for(&src, &json!({}), "newer.md").unwrap();
            let doc = make_doc::build_document(&meta, None, Some(&known)).unwrap();
            assert_eq!(
                doc["front"]["external_key"],
                json!(ek),
                "{id}: a revision keeps the stored key"
            );
            assert!(doc["skip"].is_null(), "{id}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn class_br_drop_folder_near_misses_are_dropped() {
    let dir = tmpdir("neg");
    let src = json!({"design_inbox": dir.to_string_lossy()});
    let new = at("2030-09-09T09:00:00Z");
    put(&dir, "ok.md", "# Fine\ntext\n", new);
    put(&dir, ".hidden.md", "# Hidden\n", new);
    put(&dir, "slides.pdf", "%PDF", new);
    put(&dir, "two words.md", "# Space\n", new);
    put(&dir, "moon.md", "Title: Project Moonlight\n\nsecret plan\n", new);
    put(
        &dir,
        "big.md",
        &"x".repeat(usize::try_from(inbox::MAX_BYTES).unwrap() + 1),
        new,
    );
    std::os::unix::fs::symlink(dir.join("ok.md"), dir.join("link.md")).unwrap();
    std::fs::create_dir(dir.join("sub.md")).unwrap();
    let got = inbox::list(
        &src,
        &json!({"name": "design"}),
        Some(&rules()),
        "2030-01-01T00:00:00Z",
        &json!({}),
        0,
    )
    .unwrap();
    let keys: Vec<&str> = got["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, vec!["ok.md"]);
    let d = &got["dropped"];
    assert_eq!(d["bad_name"], 4, "{d}"); // slides.pdf, two words.md, link.md, sub.md (the dot file is not counted)
    assert_eq!(d["too_large"], 1);
    assert_eq!(d["excluded"], 1);
    for bad in [
        "../ok.md",
        "link.md",
        "sub.md",
        "big.md",
        ".hidden.md",
        "/etc/passwd",
    ] {
        assert!(inbox::meta_for(&src, &json!({}), bad).is_err(), "{bad}");
    }
    // the limit keeps the oldest changes first and says so
    let many = tmpdir("lim");
    let src2 = json!({"design_inbox": many.to_string_lossy()});
    for i in 0..7 {
        put(
            &many,
            &format!("d{i}.md"),
            &format!("# D{i}\n"),
            at(&format!("2030-10-0{}T00:00:00Z", i + 1)),
        );
    }
    let got = inbox::list(
        &src2,
        &json!({"name": "design"}),
        None,
        "2030-01-01T00:00:00Z",
        &json!({}),
        3,
    )
    .unwrap();
    assert_eq!(got["candidates"].as_array().unwrap().len(), 3);
    assert_eq!(got["truncated"], true);
    assert_eq!(got["dropped"]["over_limit"], 4);
    // a missing folder lists nothing and is no error
    let gone = json!({"design_inbox": dir.join("nope").to_string_lossy()});
    let got = inbox::list(
        &gone,
        &json!({"name": "design"}),
        None,
        "2030-01-01T00:00:00Z",
        &json!({}),
        0,
    )
    .unwrap();
    assert_eq!(got["folder_missing"], true);
    assert_eq!(got["candidates"], json!([]));
    // a window after every change: nothing
    let got = inbox::list(
        &src2,
        &json!({"name": "design"}),
        None,
        "2099-01-01T00:00:00Z",
        &json!({}),
        0,
    )
    .unwrap();
    assert_eq!(got["dropped"]["before_window"], 7);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&many);
}
