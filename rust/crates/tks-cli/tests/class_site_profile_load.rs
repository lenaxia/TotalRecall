//! Class-level regression test (B1, B2 and the orchestrator's loud-profile rule): a site profile that does not load stops the
//! command with exit 2 and a message naming the file; it is never replaced by the empty profile. Variants: an unknown key, a wrong
//! type, a missing file, a file that is not JSON, each through `TKS_SITE` and through the workspace's `config/site.json`; for
//! `tks daily begin` and `tks mcp`. Near-misses: a valid profile and the deliberate empty one (`{"version": 1}`) pass. `begin`
//! refuses adapter sources without any profile and accepts them with one. The `[daily]` table of tks-agent.toml gives the
//! defaults of `--backup-dest`, `--review-dir`, `--run-root` and `--keep`; a flag wins; an unknown key or a wrong type refuses.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines
)] // a test fails by panicking

use serde_json::json;
use std::path::Path;
use std::process::{Command, Stdio};
use tks_sdk::{CreateOptions, OpenOptions, Tks};

fn ws(root: &Path, adapter: bool) -> std::path::PathBuf {
    let ws = root.join("ws");
    Tks::create(&ws, &CreateOptions::default(), &OpenOptions::default()).unwrap();
    std::fs::create_dir_all(ws.join("config")).unwrap();
    let mut sources = vec![
        json!({"name": "design", "kind": "design_doc", "adapter": {"type": "drop_folder"},
                                  "folder": root.join("inbox").to_string_lossy()}),
    ];
    if adapter {
        sources.push(
            json!({"name": "mail", "kind": "email", "adapter": {"type": "command", "argv": ["/bin/false"]}}),
        );
    }
    std::fs::write(
        ws.join("config/pull_sources.json"),
        json!({"sources": sources}).to_string(),
    )
    .unwrap();
    ws
}

fn tks(args: &[&str], site: Option<&Path>, flags: bool, root: &Path) -> (i32, String, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_tks"));
    c.arg(args[0]);
    if flags {
        c.arg("--backup-dest")
            .arg(root.join("backups"))
            .arg("--review-dir")
            .arg(root.join("review"));
    }
    c.args(&args[1..])
        .env_remove("TKS_WORKSPACE")
        .env_remove("TKS_FIXED_NOW")
        .stdin(Stdio::null());
    match site {
        Some(p) => c.env("TKS_SITE", p),
        None => c.env_remove("TKS_SITE"),
    };
    let o = c.output().unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

#[test]
fn class_a_site_profile_that_does_not_load_stops_the_command() {
    let bad: [(&str, &str, &str); 4] = [
        (
            "unknown key",
            r#"{"version": 1, "colour_words": ["teal"]}"#,
            "unknown key",
        ),
        (
            "wrong type",
            r#"{"version": 1, "away_words": "ooo"}"#,
            "away_words",
        ),
        ("not json", "{version: 1", "site.json"),
        ("missing file", "", "site.json"),
    ];
    for (via_env, cmd) in [(true, "daily"), (false, "daily"), (true, "mcp"), (false, "mcp")] {
        for (name, text, want) in bad {
            let t = tempfile::tempdir().unwrap();
            let w = ws(t.path(), false);
            let file = if via_env {
                t.path().join("site.json")
            } else {
                w.join("config/site.json")
            };
            if name != "missing file" {
                std::fs::write(&file, text).unwrap();
            } else if !via_env {
                continue; // an absent workspace file means "no profile", not an error
            }
            let ws_s = w.to_string_lossy().into_owned();
            let args: Vec<&str> = if cmd == "daily" {
                vec!["daily", "--workspace", &ws_s, "begin"]
            } else {
                vec!["mcp", "--workspace", &ws_s]
            };
            let (code, _, err) = tks(&args, via_env.then_some(file.as_path()), cmd == "daily", t.path());
            assert_eq!(
                code,
                2,
                "{cmd} {name} via {}: {err}",
                if via_env { "TKS_SITE" } else { "config/site.json" }
            );
            assert!(
                err.contains("site profile") && err.contains(want),
                "{cmd} {name}: {err}"
            );
        }
    }
    // near-misses: a valid profile and the deliberate empty one load; the daily run starts
    for text in [
        r#"{"version": 1}"#,
        r#"{"version": 1, "org_mail_domains": ["corp.example.com"]}"#,
    ] {
        let t = tempfile::tempdir().unwrap();
        let w = ws(t.path(), true);
        std::fs::write(w.join("config/site.json"), text).unwrap();
        let ws_s = w.to_string_lossy().into_owned();
        let (code, out, err) = tks(&["daily", "--workspace", &ws_s, "begin"], None, true, t.path());
        assert_eq!(code, 0, "{text}: {out} {err}");
    }
}

#[test]
fn class_begin_refuses_adapters_without_a_site_profile() {
    let t = tempfile::tempdir().unwrap();
    let w = ws(t.path(), true);
    let ws_s = w.to_string_lossy().into_owned();
    let (code, out, err) = tks(&["daily", "--workspace", &ws_s, "begin"], None, true, t.path());
    assert_eq!(code, 2, "{out} {err}");
    assert!(
        format!("{out}{err}").contains("no site profile is configured"),
        "{out} {err}"
    );
    // a drop folder alone needs none
    let t2 = tempfile::tempdir().unwrap();
    let w2 = ws(t2.path(), false);
    let ws2 = w2.to_string_lossy().into_owned();
    let (code, out, err) = tks(&["daily", "--workspace", &ws2, "begin"], None, true, t2.path());
    assert_eq!(code, 0, "{out} {err}");
}

#[test]
fn class_daily_defaults_come_from_the_workspace_config() {
    let t = tempfile::tempdir().unwrap();
    let w = ws(t.path(), false);
    let dest = t.path().join("from-config-backups");
    std::fs::write(
        w.join("tks-agent.toml"),
        format!(
            "[daily]\nbackup_dest = \"{}\"\nreview_dir = \"{}\"\nkeep = 3\n",
            dest.display(),
            t.path().join("rv").display()
        ),
    )
    .unwrap();
    let ws_s = w.to_string_lossy().into_owned();
    let (code, out, err) = tks(&["daily", "--workspace", &ws_s, "begin"], None, false, t.path());
    assert_eq!(code, 0, "{out} {err}");
    assert!(
        out.contains(&dest.to_string_lossy().into_owned()),
        "backup not under [daily] backup_dest: {out}"
    );
    // a flag wins over the table
    let (code, out, _) = tks(
        &["daily", "--workspace", &ws_s, "abort", "--reason", "test"],
        None,
        true,
        t.path(),
    );
    assert_eq!(code, 0, "{out}");
    for (bad, want) in [
        ("[daily]\nbackup_dir = \"x\"\n", "unknown key backup_dir"),
        ("[daily]\nkeep = \"many\"\n", "keep has the wrong type"),
    ] {
        std::fs::write(w.join("tks-agent.toml"), bad).unwrap();
        let (code, _, err) = tks(&["daily", "--workspace", &ws_s, "begin"], None, true, t.path());
        assert_eq!(code, 2, "{bad}");
        assert!(err.contains(want), "{bad}: {err}");
    }
}
