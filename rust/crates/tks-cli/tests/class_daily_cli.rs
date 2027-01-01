//! CLI-1 (debt10-fix PIPE-CLI, debt-pass10 row 4): class `class_daily_pipeline_through_the_binary`. The daily pipeline's step changes
//! (SG-7 `take` refuses an unlisted key, SG-1 a silent source in the digest, SG-5 the focused review line, SG-3 the auto-close before
//! the pack) were each tested on the function under the command, so a renamed `documents.list` key, a lost `--min-docs` in
//! `review_pack_size`'s subprocess or a read-only store open in `finish` passed every test. This test runs the shipped binary:
//! `tks daily begin`, `candidates` (the design drop folder and two mail sources whose adapter is a stub), `take`, `source`,
//! `finish` on a temporary workspace, and reads what they print:
//! - an unlisted `take` key exits 2 and records nothing; a listed one is written;
//! - a pulled source listed with no candidate while its newest document is 3+ weekdays old and another source's is newer is named
//!   in the digest (`meetings: no summary mail since MM-DD`), and the header drops `Sources ok.`;
//! - the digest's review line is the focused one (`named in 3+ documents or a likely variant`, `--min-docs 3`);
//! - the row rule A answers is closed before the pack: `autoclose.closed {A: 1}` and the line's offered + not offered counts are the
//!   rows still open;
//! - `finish` answers no `error` anywhere and the digest no failure.
//!
//! Near misses: a silent source whose newest document is from yesterday is not named; a surface two entities answer stays open.
//! 6 worlds (invented names; the silent source meetings or email; the newer document a mail, ticket, chat or meeting; the dropped
//! file markdown, text or HTML; 0 or 12 unrelated open rows and documents). The document dates are days before today, not
//! 2029-2031, because the digest counts weekdays up to the real clock (`local_today`).
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::similar_names
)] // class tests: a test fails by panicking

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tks_sdk::{Api, CreateOptions, OpenOptions, Tks};
use tks_store::Store as _;

/// The stub source adapter (`spec/source-adapter.md`): serves the mail sources of the configuration and lists no candidate.
const STUB: &str = r#"#!/usr/bin/env python3
import json, sys
cmd = sys.argv[1]
def out(m):
    print(json.dumps(m), flush=True)
if cmd == "hello":
    out({"type": "hello", "protocol": "tks-source/1", "adapter": "stub", "version": "0",
         "sources": [{"name": n, "kinds": [k], "marks": "window", "until": False}
                     for n, k in (("meetings", "meeting_summary"), ("email", "email"), ("tickets", "ticket"), ("slack", "slack"))]})
elif cmd == "list":
    out({"type": "summary", "dropped": {}, "truncated": False})
else:
    out({"type": "error", "code": "refused", "message": "no such item"})
    sys.exit(2)
"#;

struct World {
    /// the silent pulled source and its digest noun
    silent: (&'static str, &'static str, &'static str),
    /// the prefix of the other source's newer document
    newer: &'static str,
    /// the dropped file's extension
    ext: &'static str,
    /// the registry's service (rule A closes its name) and the ambiguous name two entities share
    service: &'static str,
    shared: &'static str,
    /// the plain open name nothing answers
    plain: &'static str,
    /// the silent source's newest document is old (named) or from yesterday (near miss)
    old: bool,
    growth: usize,
}

fn worlds() -> Vec<World> {
    vec![
        World {
            silent: ("meetings", "ms", "summary mail"),
            newer: "em",
            ext: "md",
            service: "Quorrel Ledger",
            shared: "Tamsin",
            plain: "Brackenford rota",
            old: true,
            growth: 0,
        },
        World {
            silent: ("email", "em", "mail"),
            newer: "tk",
            ext: "txt",
            service: "Halvane Relay",
            shared: "Ossory",
            plain: "Wickmere audit",
            old: true,
            growth: 12,
        },
        World {
            silent: ("meetings", "ms", "summary mail"),
            newer: "sl",
            ext: "html",
            service: "Pellucid Gate",
            shared: "Varrow",
            plain: "Dunmore sweep",
            old: true,
            growth: 12,
        },
        World {
            silent: ("email", "em", "mail"),
            newer: "ms",
            ext: "md",
            service: "Corvane Index",
            shared: "Elspet",
            plain: "Gorsemoor list",
            old: true,
            growth: 0,
        },
        World {
            silent: ("meetings", "ms", "summary mail"),
            newer: "tk",
            ext: "txt",
            service: "Marrowfin Hub",
            shared: "Idris",
            plain: "Saltreed board",
            old: false,
            growth: 0,
        },
        World {
            silent: ("email", "em", "mail"),
            newer: "sl",
            ext: "md",
            service: "Thistlewick Feed",
            shared: "Rowan",
            plain: "Fennick drill",
            old: false,
            growth: 12,
        },
    ]
}

/// `YYYY-MM-DD` of a day number (days since 1970-01-01).
fn ymd(z: i64) -> String {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Today's day number, Pacific (the digest's `local_today`, within a day either way of UTC).
fn today() -> i64 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    (i64::try_from(secs).unwrap() - 8 * 3600).div_euclid(86_400)
}

fn daily(ws: &Path, root: &Path, path: &str, args: &[&str]) -> (i32, Value, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_tks"))
        .arg("daily")
        .arg("--workspace")
        .arg(ws)
        .arg("--run-root")
        .arg(root.join("runs"))
        .arg("--backup-dest")
        .arg(root.join("backups"))
        .arg("--review-dir")
        .arg(root.join("review"))
        .arg("--pull-lock-wait")
        .arg("5")
        .args(args)
        .env("PATH", path)
        .env_remove("TKS_WORKSPACE")
        .env_remove("TKS_HTTP_TOKEN")
        .env_remove("TKS_CORPUS")
        .env_remove("TKS_DB")
        .env_remove("TKS_FIXED_NOW")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let v = serde_json::from_str(&text).unwrap_or(Value::Null);
    (
        out.status.code().unwrap_or(-1),
        v,
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// Every key named `error` in a JSON value, with its path.
fn errors(v: &Value, at: &str, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                if k == "error" {
                    out.push(format!("{at}.{k}: {x}"));
                }
                errors(x, &format!("{at}.{k}"), out);
            }
        }
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                errors(x, &format!("{at}[{i}]"), out);
            }
        }
        _ => {}
    }
}

/// D53: the stub adapter's argv. The stub is written 0644 and run as `/bin/sh -c 'exec python3 "$0" "$@"' <stub>`, so no test thread
/// ever executes a file it has just written: a child another thread forked in between still holds the writing descriptor until
/// its own exec, and Linux refuses to execute a file open for writing (ETXTBSY), as in a740136b.
fn stub_argv(stub: &std::path::Path) -> Value {
    json!(["/bin/sh", "-c", "exec python3 \"$0\" \"$@\"", stub])
}

/// The workspace of a world: its documents, registry and open review rows; its config, drop folder and stub server.
fn setup(w: &World, wi: usize, root: &Path) -> (PathBuf, String, String) {
    let ws = root.join("ws");
    let tks = Tks::create(
        &ws,
        &CreateOptions::default(),
        &OpenOptions {
            require_keys: false,
            ..OpenOptions::default()
        },
    )
    .unwrap();
    let t = today();
    let put = |id: &str, day: &str, body: &str| {
        tks.call(
            "documents.put",
            &json!({"external_key": id, "doc_id": id, "date": day, "fidelity": "RAW_TRANSCRIPT",
                    "text": format!("Source: note\nSubject: {id}\nDate: {day}\n\n{body}\n")}),
        )
        .unwrap();
    };
    let (silent_day, newer_day) = if w.old { (t - 40, t - 1) } else { (t - 1, t) };
    let sd = ymd(silent_day).replace('-', "");
    put(
        &format!("{}-{sd}-0{wi}", w.silent.1),
        &ymd(silent_day),
        &format!("The {} sync went well.", w.plain),
    );
    let nd = ymd(newer_day).replace('-', "");
    put(
        &format!("{}-{nd}-1{wi}", w.newer),
        &ymd(newer_day),
        &format!("{} moved to the new rack.", w.service),
    );
    for g in 0..w.growth {
        put(
            &format!("dd-{sd}-g{g:02}"),
            &ymd(silent_day - 1),
            &format!("Gannet drill {g} notes."),
        );
    }
    tks.with_dispatcher(|x| {
        let st = &x.tks.store;
        st.add_entity(
            &format!("svc{wi}"),
            "Service",
            w.service,
            &[w.service.to_string()],
        )
        .unwrap();
        st.add_entity(
            &format!("pa{wi}"),
            "Person",
            &format!("{} Okafor", w.shared),
            &[w.shared.to_string()],
        )
        .unwrap();
        st.add_entity(
            &format!("pb{wi}"),
            "Person",
            &format!("{} Lindqvist", w.shared),
            &[w.shared.to_string()],
        )
        .unwrap();
        let first = format!("{}-{nd}-1{wi}.md", w.newer);
        for surf in [
            w.service.to_uppercase(),
            w.shared.to_string(),
            w.plain.to_string(),
        ] {
            st.open_clarification(&surf, &first, "open", None, None, None)
                .unwrap();
        }
        for g in 0..w.growth {
            st.open_clarification(&format!("Gannet drill {g}"), &first, "open", None, None, None)
                .unwrap();
        }
    })
    .unwrap();
    drop(tks);
    let inbox = root.join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    let file = format!("plan-{wi}.{}", w.ext);
    let body = format!(
        "Title: {} plan\n\nThe {} plan moves the rota to Thursdays.\n",
        w.plain, w.plain
    );
    std::fs::write(
        inbox.join(&file),
        if w.ext == "html" {
            format!("<html><body><p>{body}</p></body></html>")
        } else {
            body
        },
    )
    .unwrap();
    std::fs::create_dir_all(ws.join("config")).unwrap();
    // B2: adapter sources need a configured site profile; `{"version": 1}` is the deliberate empty one
    std::fs::write(ws.join("config").join("site.json"), r#"{"version": 1}"#).unwrap();
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(
        ws.join("config").join("pull_sources.json"),
        json!({"owner_login": "qvale", "ticket_groups": [], "sources": [
            {"name": "meetings", "kind": "meeting_summary", "adapter": {"type": "command", "argv": stub_argv(&bin.join("stub-adapter"))}},
            {"name": "email", "kind": "email", "adapter": {"type": "command", "argv": stub_argv(&bin.join("stub-adapter"))}},
            {"name": "tickets", "kind": "ticket", "adapter": {"type": "command", "argv": stub_argv(&bin.join("stub-adapter"))}},
            {"name": "design", "kind": "design_doc", "adapter": {"type": "drop_folder"}, "folder": inbox.to_string_lossy()},
            {"name": "slack", "kind": "slack", "adapter": {"type": "command", "argv": stub_argv(&bin.join("stub-adapter"))}}
        ]})
        .to_string(),
    )
    .unwrap();
    std::fs::write(ws.join("config").join("excludes.toml"), "").unwrap();
    std::fs::write(ws.join("tks-agent.toml"), "workspace = \".\"\n").unwrap();
    std::fs::write(bin.join("stub-adapter"), STUB).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(ws.join("tks-agent.toml"), std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    (ws, path, file)
}

#[test]
fn class_daily_pipeline_through_the_binary() {
    let mut bad: Vec<String> = Vec::new();
    for (wi, w) in worlds().iter().enumerate() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (ws, path, file) = setup(w, wi, root);
        let tag = format!("world {wi} ({})", w.service);
        let (code, begin, err) = daily(&ws, root, &path, &["begin"]);
        if code != 0 {
            bad.push(format!("{tag}: begin exit {code}: {begin} {err}"));
            continue;
        }
        let (code, c, err) = daily(
            &ws,
            root,
            &path,
            &[
                "candidates",
                "--source",
                "design",
                "--since",
                "2000-01-01T00:00:00Z",
            ],
        );
        let keys: Vec<String> = c["candidates"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x["key"].as_str().map(str::to_string))
            .collect();
        if code != 0 || keys != [file.clone()] {
            bad.push(format!("{tag}: design candidates exit {code}: {c} {err}"));
        }
        let since = ymd(today() - 60);
        let (code, c, err) = daily(
            &ws,
            root,
            &path,
            &["candidates", "--source", w.silent.0, "--since", &since],
        );
        if code != 0 || c["candidates"].as_array().is_none_or(|a| !a.is_empty()) {
            bad.push(format!("{tag}: {} candidates exit {code}: {c} {err}", w.silent.0));
        }
        // SG-7: a key the listing did not offer is refused (exit 2) and recorded nowhere
        let stray = format!("stray-{wi}.md");
        let (code, t, _) = daily(&ws, root, &path, &["take", "--source", "design", "--key", &stray]);
        if code != 2 || t.get("error").is_none() {
            bad.push(format!("{tag}: take of an unlisted key exit {code}: {t}"));
        }
        let (code, t, err) = daily(&ws, root, &path, &["take", "--source", "design", "--key", &file]);
        if code != 0 || t["items"][0]["outcome"] != json!("written") {
            bad.push(format!("{tag}: take exit {code}: {t} {err}"));
        }
        for s in ["design", w.silent.0] {
            let (code, r, err) = daily(&ws, root, &path, &["source", "--source", s, "--status", "ok"]);
            if code != 0 {
                bad.push(format!("{tag}: source {s} exit {code}: {r} {err}"));
            }
        }
        // D41: no pause before the closing backup; one in the same second as `begin`'s gets its own name (`<stamp>-2`)
        let (code, fin, err) = daily(&ws, root, &path, &["finish", "--no-recall-check"]);
        if code != 0 {
            bad.push(format!("{tag}: finish exit {code}: {fin} {err}"));
            continue;
        }
        let mut errs = Vec::new();
        errors(&fin, "finish", &mut errs);
        if !errs.is_empty() || fin["digest"]["failures"].as_array().is_none_or(|a| !a.is_empty()) {
            bad.push(format!(
                "{tag}: finish errors {errs:?}, failures {}",
                fin["digest"]["failures"]
            ));
        }
        let text = fin["digest"]["text"].as_str().unwrap_or("").to_string();
        let lines: Vec<&str> = text.lines().collect();
        // SG-1: the silent source by name (or, near miss, not at all)
        let named = format!("{}: no {} since ", w.silent.0, w.silent.2);
        if text.contains(&named) != w.old {
            bad.push(format!(
                "{tag}: silent source named {} (want {}): {text}",
                text.contains(&named),
                w.old
            ));
        }
        // SG-3: the row rule A answers closed (the shared name stays open), before the pack
        if fin["autoclose"]["closed"] != json!({"A": 1, "B": 0}) {
            bad.push(format!("{tag}: autoclose {}", fin["autoclose"]));
        }
        // SG-5: the focused review line; its offered + not offered = the rows still open (the closed one is not counted)
        let open = 2 + w.growth;
        let review = lines
            .iter()
            .find(|l| l.starts_with("Review (optional): "))
            .copied()
            .unwrap_or("");
        let nums: Vec<usize> = review
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|x| x.parse().ok())
            .collect();
        let focused = review.contains(" question(s) named in 3+ documents or a likely variant (")
            && review.ends_with("review 20 --min-docs 3");
        if !focused || nums.len() < 4 || nums[1] + nums[3] != open {
            bad.push(format!(
                "{tag}: review line {review:?} (want focused, {open} open)"
            ));
        }
        // SG-3 on disk, as a new process reads the store
        let st = tks_workspace::Workspace::open(&ws, true, None)
            .unwrap()
            .open_store_raw(true)
            .unwrap();
        let status = |s: &str| {
            st.query("SELECT status FROM clarifications WHERE surface=?", &[json!(s)])
                .unwrap()[0]["status"]
                .as_str()
                .unwrap_or("")
                .to_string()
        };
        if status(&w.service.to_uppercase()) != "auto"
            || status(w.shared) != "open"
            || status(w.plain) != "open"
        {
            bad.push(format!(
                "{tag}: rows {} / {} / {}",
                status(&w.service.to_uppercase()),
                status(w.shared),
                status(w.plain)
            ));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
