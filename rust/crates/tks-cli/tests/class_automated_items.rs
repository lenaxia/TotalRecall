//! D47, through the shipped binary: `tks daily begin`, `candidates`, `take`, `drop` on a temporary workspace whose `tickets`, `mail`
//! and `chat` sources are a stub command adapter and whose `design` source is a drop folder. The stub behaves as a real adapter of
//! `tks-source/1`: its hello declares `"automation": "judge"`, and an automated item is sent as a document with `meta.automated`
//! only when the request carries `--automation judge`; without the flag it drops the item itself (`automated` error, exit 7).
//!
//! Class `class_automated_item_addressed_to_owner_is_kept` (D47): an item whose every message is automated is taken when it is
//! addressed to the owner (named by display name or `Last, First`, login or address, assigned to the owner, the owner its only direct
//! recipient, `addressed_to_owner`) and carries an instruction (acknowledge, action required, you are listed as, a deadline
//! with a consequence, a report that it was escalated): tickets, mail, a chat bot's direct message and a drop-folder file. The agent's
//! own `drop --reason "automated notice"` of such an item is judged by the same rule (the item is written). Near misses dropped
//! under the rule: an automated notification not addressed to the owner (with an instruction to someone else), an owner-addressed
//! newsletter without an instruction, a bot message in a channel. A person's mail is written as before. A drop-folder file saved with a BOM
//! and CRLF line ends gives the same facts (`Automated`, `To`, `Assignee`, `Created`), and its document's front matter and `Created:`
//! line are read as D20 reads them.
//!
//! Class `class_dropped_automation_is_reoffered_after_rule_change` (D47): a candidate an earlier run dropped as automation under an
//! older rule (no `rule`, reason `automation only (fetch)` or an agent's `automated notice`) is offered again and judged by the
//! current rule, also when the source's mark has moved past it (the window opens back to it); a drop under the current rule, a `written`, an `excluded` and a drop for another reason (`duplicate`) stay decided.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::type_complexity
)] // class tests: a test fails by panicking

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tks_sdk::{CreateOptions, OpenOptions, Tks};

const STUB: &str = r#"#!/usr/bin/env python3
import json, os, sys
data = json.load(open(os.path.realpath(sys.argv[0]) + ".json"))
cmd = sys.argv[1]
args = dict(zip(sys.argv[2::2], sys.argv[3::2]))
judge = args.get("--automation") == "judge"
def out(m):
    print(json.dumps(m), flush=True)
if cmd == "hello":
    out({"type": "hello", "protocol": "tks-source/1", "adapter": "stub", "version": "0",
         "sources": [{"name": n, "kinds": [k], "marks": "window", "until": False, "automation": "judge"} for n, k in data["serves"]]})
elif cmd == "list":
    for c in data["list"].get(args["--source"], []):
        if c["last"] >= args.get("--since", ""):
            out(dict(c, type="candidate"))
    out({"type": "summary", "dropped": {}, "truncated": False})
else:
    m = data["fetch"].get(args["--key"])
    if m is None:
        out({"type": "error", "code": "refused", "message": "no such item"})
        sys.exit(2)
    if m.get("automated") and not judge:
        out({"type": "error", "code": "automated", "message": "automation only"})
        sys.exit(7)
    out({"type": "document", "meta": m})
"#;

/// D53: the stub adapter's argv. The stub is written 0644 and run as `/bin/sh -c 'exec python3 "$0" "$@"' <stub>`, so no test thread
/// ever executes a file it has just written: a child another thread forked in between still holds the writing descriptor until
/// its own exec, and Linux refuses to execute a file open for writing (ETXTBSY), as in a740136b.
fn stub_argv(stub: &std::path::Path) -> Value {
    json!(["/bin/sh", "-c", "exec python3 \"$0\" \"$@\"", stub])
}

const LAST: &str = "2030-04-02T09:00:00Z";

/// One owner and how the worlds name them.
struct Owner {
    name: &'static str,
    last_first: &'static str,
    login: &'static str,
    address: &'static str,
}

const OWNERS: [Owner; 6] = [
    Owner {
        name: "Nell Ashby",
        last_first: "Ashby, Nell",
        login: "nashby",
        address: "nell.ashby@example.com",
    },
    Owner {
        name: "Corvin Lisle",
        last_first: "Lisle, Corvin",
        login: "clisle",
        address: "corvin.lisle@example.org",
    },
    Owner {
        name: "Imra Quist",
        last_first: "Quist, Imra",
        login: "iquist",
        address: "imra@quist.example.net",
    },
    Owner {
        name: "Teodor Vane",
        last_first: "Vane, Teodor",
        login: "tvane",
        address: "tvane@example.com",
    },
    Owner {
        name: "Ysolt Barrow",
        last_first: "Barrow, Ysolt",
        login: "ybarrow",
        address: "ysolt.barrow@example.org",
    },
    Owner {
        name: "Fenna Okoro",
        last_first: "Okoro, Fenna",
        login: "fokoro",
        address: "fenna.okoro@example.com",
    },
];

fn daily(ws: &Path, root: &Path, path: &str, now: &str, args: &[&str]) -> (i32, Value, String) {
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
        .env_remove("TKS_SITE")
        .env("TKS_FIXED_NOW", now)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    (
        out.status.code().unwrap_or(-1),
        serde_json::from_str(&text).unwrap_or(Value::Null),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn setup(root: &Path, o: &Owner, data: &Value) -> (PathBuf, String, PathBuf) {
    let ws = root.join("ws");
    drop(
        Tks::create(
            &ws,
            &CreateOptions::default(),
            &OpenOptions {
                require_keys: false,
                ..OpenOptions::default()
            },
        )
        .unwrap(),
    );
    let inbox = root.join("inbox");
    std::fs::create_dir_all(&inbox).unwrap();
    let cfg = ws.join("config");
    std::fs::create_dir_all(&cfg).unwrap();
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let stub = bin.join("stub-adapter");
    let cmd = |n: &str, k: &str| json!({"name": n, "kind": k, "window": "time", "adapter": {"type": "command", "argv": stub_argv(&stub)}});
    std::fs::write(
        cfg.join("pull_sources.json"),
        json!({"owner_login": o.login, "owner_names": [o.name], "owner_addresses": [o.address], "sources": [
            cmd("tickets", "ticket"), cmd("mail", "email"), cmd("chat", "slack"),
            {"name": "design", "kind": "design_doc", "adapter": {"type": "drop_folder"}, "folder": inbox.to_string_lossy()}
        ]})
        .to_string(),
    )
    .unwrap();
    std::fs::write(cfg.join("excludes.toml"), "ids = [\"EXC-1\"]\n").unwrap();
    std::fs::write(cfg.join("site.json"), r#"{"version": 1}"#).unwrap();
    std::fs::write(ws.join("tks-agent.toml"), "workspace = \".\"\n").unwrap();
    std::fs::write(&stub, STUB).unwrap();
    std::fs::write(bin.join("stub-adapter.json"), data.to_string()).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(ws.join("tks-agent.toml"), std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    (ws, path, inbox)
}

fn ticket(key: &str, from: &str, assignee: &str, desc: &str) -> Value {
    json!({"kind": "ticket", "external_key": key, "subject": format!("{key} review"), "from": from, "received_at": LAST,
           "created_at": LAST, "assignee": assignee, "automated": true, "description": desc, "entries": []})
}

fn mail(key: &str, from: &str, to: &[&str], text: &str, automated: bool) -> Value {
    let mut m = json!({"kind": "email", "external_key": key, "subject": format!("Notice {key}"), "from": from, "received_at": LAST,
                       "to": to, "messages": [{"sender": from, "at": LAST, "text": text}]});
    if automated {
        m["automated"] = json!(true);
    }
    m
}

fn chat(key: &str, text: &str, addressed: bool) -> Value {
    json!({"kind": "slack", "external_key": key, "received_at": LAST, "automated": true, "addressed_to_owner": addressed,
           "channel": if addressed { "D0BOT" } else { "C0BUILDS" },
           "messages": [{"sender": "review-bot", "at": LAST, "text": text, "label": "bot"}]})
}

/// Every item of a world: (source, key, meta, the outcome expected after `take`).
fn items(o: &Owner, wi: usize) -> Vec<(&'static str, String, Value, &'static str)> {
    let y = 2029 + (wi % 3);
    let named = if wi.is_multiple_of(2) {
        o.name
    } else {
        o.last_first
    };
    vec![
        (
            "tickets",
            format!("QT-{y}1"),
            ticket(
                &format!("QT-{y}1"),
                "Access Review System",
                "review-queue",
                &format!(
                    "{named}: you are listed as the approver for this access review. Please confirm it within 7 days; unanswered reviews are passed to the skip-level manager."
                ),
            ),
            "written",
        ),
        (
            "tickets",
            format!("QT-{y}2"),
            ticket(
                &format!("QT-{y}2"),
                "Halyard Compliance Bot",
                &format!("{} <{}>", o.last_first, o.address),
                "Action required: please approve the attestation.",
            ),
            "written",
        ),
        (
            "tickets",
            format!("QT-{y}3"),
            ticket(
                &format!("QT-{y}3"),
                "Grant Desk",
                "review-queue",
                &format!(
                    "Owner login {}: please confirm the grant by {y}-05-01 or it will be reassigned.",
                    o.login
                ),
            ),
            "written",
        ),
        (
            "mail",
            format!("m-{wi}-1"),
            mail(
                &format!("m-{wi}-1"),
                "Lockbox Notices <noreply@lockbox.example.org>",
                &[&format!("{} <{}>", o.last_first, o.address)],
                "Your response is required: confirm the vault owners.",
                true,
            ),
            "written",
        ),
        (
            "mail",
            format!("m-{wi}-2"),
            mail(
                &format!("m-{wi}-2"),
                "Escalations <escalations@example.org>",
                &[],
                &format!(
                    "The ticket assigned to {} was handed over to your director.",
                    o.address
                ),
                true,
            ),
            "written",
        ),
        (
            "chat",
            format!("dm-{wi}"),
            chat(
                &format!("dm-{wi}"),
                "Reminder: please acknowledge the access review today.",
                true,
            ),
            "written",
        ),
        // near misses
        (
            "mail",
            format!("m-{wi}-3"),
            mail(
                &format!("m-{wi}-3"),
                "Build Robot <noreply@ci.example.org>",
                &["all-eng@example.org"],
                "Please acknowledge the change freeze notice for the Tidewell team.",
                true,
            ),
            "dropped",
        ),
        (
            "mail",
            format!("m-{wi}-4"),
            mail(
                &format!("m-{wi}-4"),
                "Platform Newsletter <news@example.org>",
                &[&format!("{} <{}>", o.last_first, o.address)],
                &format!(
                    "Hi {}, here is this week's roundup of platform news and the new cafeteria menu.",
                    o.name
                ),
                true,
            ),
            "dropped",
        ),
        (
            "chat",
            format!("ch-{wi}"),
            chat(&format!("ch-{wi}"), "Build 2030.4 of orchard-api passed.", false),
            "dropped",
        ),
        (
            "mail",
            format!("m-{wi}-5"),
            mail(
                &format!("m-{wi}-5"),
                "Pike, Dana <dpike@example.com>",
                &[&format!("{} <{}>", o.last_first, o.address)],
                "Can you review the Wrenfield plan?",
                false,
            ),
            "written",
        ),
    ]
}

fn data_of(items: &[(&'static str, String, Value, &'static str)], extra: &[(&str, &str, Value)]) -> Value {
    let mut list = serde_json::Map::new();
    let mut fetch = serde_json::Map::new();
    for (s, k, m, _) in items {
        list.entry((*s).to_string())
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .unwrap()
            .push(json!({"key": k, "last": LAST, "title": k}));
        fetch.insert(k.clone(), m.clone());
    }
    for (s, k, m) in extra {
        list.entry((*s).to_string())
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .unwrap()
            .push(json!({"key": k, "last": LAST, "title": k}));
        fetch.insert((*k).to_string(), m.clone());
    }
    json!({"serves": [["tickets", "ticket"], ["mail", "email"], ["chat", "slack"]], "list": list, "fetch": fetch})
}

#[test]
fn class_automated_item_addressed_to_owner_is_kept() {
    let mut bad: Vec<String> = Vec::new();
    for (wi, o) in OWNERS.iter().enumerate() {
        let its = items(o, wi);
        // the agent drops two items itself as automated: the rule decides (one is an instruction to the owner, one a newsletter)
        let drop_kept = mail(
            &format!("m-{wi}-6"),
            "Access Review System <noreply@review.example.org>",
            &[&format!("{} <{}>", o.last_first, o.address)],
            "Reply within 3 business days, after which this review is reassigned to Dana Pike.",
            true,
        );
        let drop_gone = mail(
            &format!("m-{wi}-7"),
            "Platform Newsletter <news@example.org>",
            &[&format!("{} <{}>", o.last_first, o.address)],
            "This month in platform news.",
            true,
        );
        let k6 = format!("m-{wi}-6");
        let k7 = format!("m-{wi}-7");
        let data = data_of(&its, &[("mail", &k6, drop_kept), ("mail", &k7, drop_gone)]);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (ws, path, inbox) = setup(root, o, &data);
        // the drop folder: an automated export addressed to the owner with an instruction, and one that is not addressed
        std::fs::write(inbox.join(format!("review-{wi}.md")), format!("Title: Access review {wi}\nAutomated: yes\nTo: {} <{}>\n\nPlease sign off the review by {}-06-01 or it will be escalated to the Wexmoor review board.\n", o.last_first, o.address, 2029 + wi % 3)).unwrap();
        std::fs::write(inbox.join(format!("digest-{wi}.md")), "Title: Weekly digest\nAutomated: yes\nTo: all-staff@example.org\n\nPlease acknowledge receipt of the weekly digest.\n").unwrap();
        // D47 x D20: the same header facts in a file saved with a BOM and CRLF line ends (Windows editors, exported mail). Addressed
        // by `To:` in even worlds and by `Assignee:` (the owner's login) in odd ones; `Created:` as a Pacific offset or a UTC instant
        // of the same Pacific day. The near misses carry the facts too: a notice to a list, and the owner as one of two recipients.
        let y = 2029 + wi % 3;
        let created = if wi % 2 == 0 {
            format!("{y}-03-02T23:30:00-08:00")
        } else {
            format!("{y}-03-03T06:30:00Z")
        };
        let (to, assignee) = if wi % 2 == 0 {
            (format!("{} <{}>", o.name, o.address), "queue-review".to_string())
        } else {
            ("all-reviewers@example.org".to_string(), o.login.to_string())
        };
        let yes = if wi % 3 == 0 { "true" } else { "yes" };
        std::fs::write(inbox.join(format!("review-bom-{wi}.md")), format!("\u{feff}Title: Quarterly review {wi}\r\nAutomated: {yes}\r\nTo: {to}\r\nAssignee: {assignee}\r\nCreated: {created}\r\n\r\nPlease confirm the review within 7 days; unanswered reviews are passed to the Harrowgate board.\r\n")).unwrap();
        // the owner is one of two direct recipients and the text names nobody: not addressed to the owner
        std::fs::write(inbox.join(format!("shared-bom-{wi}.md")), format!("\u{feff}Title: Shared review {wi}\r\nAutomated: {yes}\r\nTo: {} <{}>; records@example.org\r\nCreated: {created}\r\n\r\nPlease confirm the review within 7 days; unanswered reviews are passed to the Harrowgate board.\r\n", o.name, o.address)).unwrap();
        std::fs::write(inbox.join(format!("notice-bom-{wi}.md")), format!("\u{feff}Title: Maintenance notice {wi}\r\nAutomated: {yes}\r\nTo: all-staff@example.org\r\nAssignee: queue-ops\r\nCreated: {created}\r\n\r\nPlease acknowledge the maintenance window within 7 days.\r\n")).unwrap();
        let now = "2030-04-03T10:00:00Z";
        let (code, _, err) = daily(&ws, root, &path, now, &["begin"]);
        assert_eq!(code, 0, "begin: {err}");
        let mut outcome = std::collections::BTreeMap::new();
        for s in ["tickets", "mail", "chat", "design"] {
            let (code, c, err) = daily(
                &ws,
                root,
                &path,
                now,
                &["candidates", "--source", s, "--since", "2000-01-01T00:00:00Z"],
            );
            if code != 0 {
                bad.push(format!("world {wi}: candidates {s} exit {code}: {err}"));
                continue;
            }
            let keys: Vec<String> = c["candidates"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| x["key"].as_str().map(str::to_string))
                .filter(|k| *k != k6 && *k != k7)
                .collect();
            if keys.is_empty() {
                continue;
            }
            let mut a = vec!["take", "--source", s];
            for k in &keys {
                a.extend(["--key", k.as_str()]);
            }
            let (code, t, err) = daily(&ws, root, &path, now, &a);
            if code != 0 {
                bad.push(format!("world {wi}: take {s} exit {code}: {err}"));
            }
            for it in t["items"].as_array().into_iter().flatten() {
                outcome.insert(
                    it["key"].as_str().unwrap_or("").to_string(),
                    it["outcome"].as_str().unwrap_or("").to_string(),
                );
            }
        }
        for k in [&k6, &k7] {
            let (code, d, err) = daily(
                &ws,
                root,
                &path,
                now,
                &[
                    "drop",
                    "--source",
                    "mail",
                    "--key",
                    k,
                    "--reason",
                    "automated notice",
                ],
            );
            if code != 0 {
                bad.push(format!("world {wi}: drop {k} exit {code}: {err}"));
            }
            outcome.insert(k.clone(), d["outcome"].as_str().unwrap_or("").to_string());
        }
        let mut want: Vec<(String, &str)> = its.iter().map(|(_, k, _, w)| (k.clone(), *w)).collect();
        want.extend([
            (k6.clone(), "written"),
            (k7.clone(), "dropped"),
            (format!("review-{wi}.md"), "written"),
            (format!("digest-{wi}.md"), "dropped"),
            (format!("review-bom-{wi}.md"), "written"),
            (format!("notice-bom-{wi}.md"), "dropped"),
            (format!("shared-bom-{wi}.md"), "dropped"),
        ]);
        for (k, w) in want {
            let got = outcome.get(&k).map_or("missing", String::as_str);
            if got != w {
                bad.push(format!("world {wi} ({}): {k} {got}, want {w}", o.name));
            }
        }
        // a rule drop says why and under which rule
        let runs: Vec<PathBuf> = std::fs::read_dir(root.join("runs"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join("state.json").is_file())
            .collect();
        let st: Value =
            serde_json::from_str(&std::fs::read_to_string(runs[0].join("state.json")).unwrap()).unwrap();
        // the BOM / CRLF file's document: front matter read without a warning (D20), its `Created:` header line kept, and the
        // deadline counted from it (7 days after the Pacific creation day)
        let bom = &st["items"][format!("review-bom-{wi}.md")];
        match bom["doc_file"].as_str().map(std::fs::read_to_string) {
            Some(Ok(doc)) => {
                let fm = tks_agent::pipeline::read_front_matter(&doc);
                let created_line = format!("Created: {created}");
                if !fm.warnings.is_empty() || fm.meta.get("external_key").is_none() {
                    bad.push(format!(
                        "world {wi}: BOM/CRLF document front matter {:?} {:?}",
                        fm.meta, fm.warnings
                    ));
                }
                if !fm
                    .body
                    .lines()
                    .take(20)
                    .any(|l| l.trim_end_matches('\r') == created_line)
                    || fm.body.contains('\u{feff}')
                {
                    bad.push(format!(
                        "world {wi}: BOM/CRLF document lost its Created line: {:?}",
                        tks_pull::pystr::head(&fm.body, 300)
                    ));
                }
                let anchor =
                    tks_pull::make_doc::local_date(&created, "America/Los_Angeles").unwrap_or_default();
                let due = tks_pull::automation::escalation_clause(&fm.body, &anchor).map(|c| (c.due, c.to));
                if anchor != format!("{y}-03-02")
                    || due != Some((format!("{y}-03-09"), "the Harrowgate board".to_string()))
                {
                    bad.push(format!("world {wi}: BOM/CRLF deadline from {anchor}: {due:?}"));
                }
            }
            other => bad.push(format!(
                "world {wi}: BOM/CRLF review has no document: {bom} {other:?}"
            )),
        }
        let it = &st["items"][format!("m-{wi}-4")];
        if !it["reason"].as_str().unwrap_or("").starts_with("automated") || it["rule"].as_str().is_none() {
            bad.push(format!("world {wi}: newsletter drop recorded as {it}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn class_dropped_automation_is_reoffered_after_rule_change() {
    let mut bad: Vec<String> = Vec::new();
    for (wi, o) in OWNERS.iter().enumerate() {
        let y = 2029 + wi % 3;
        let ack = ticket(
            &format!("QT-{y}9"),
            "Access Review System",
            "review-queue",
            &format!(
                "{}: owner action needed, approve this request within one week or the item goes to your director.",
                o.name
            ),
        );
        let notice = mail(
            &format!("n-{wi}"),
            "Escalations <escalations@example.org>",
            &[&format!("{} <{}>", o.last_first, o.address)],
            &format!("{}, please acknowledge: your ticket QT-{y}9 is due.", o.name),
            true,
        );
        // (key, source, meta, earlier outcome, earlier reason, earlier rule, offered again)
        let earlier: Vec<(String, &str, Value, &str, &str, Option<&str>, bool)> = vec![
            (
                format!("QT-{y}9"),
                "tickets",
                ack,
                "dropped",
                "automation only (fetch)",
                None,
                true,
            ),
            (
                format!("n-{wi}"),
                "mail",
                notice,
                "dropped",
                "automated notice",
                None,
                true,
            ),
            (
                format!("x-{wi}"),
                "mail",
                mail(
                    &format!("x-{wi}"),
                    "Ops Bot <bot@example.org>",
                    &[],
                    "Nightly job finished.",
                    true,
                ),
                "dropped",
                "automated, not addressed to the owner",
                Some("automation-2"),
                false,
            ),
            (
                format!("w-{wi}"),
                "mail",
                mail(
                    &format!("w-{wi}"),
                    "Pike, Dana <dpike@example.com>",
                    &[],
                    "Notes.",
                    false,
                ),
                "written",
                "",
                None,
                false,
            ),
            (
                format!("d-{wi}"),
                "mail",
                mail(
                    &format!("d-{wi}"),
                    "Pike, Dana <dpike@example.com>",
                    &[],
                    "Copy.",
                    false,
                ),
                "dropped",
                "duplicate",
                None,
                false,
            ),
            (
                format!("e-{wi}"),
                "mail",
                mail(
                    &format!("e-{wi}"),
                    "Pike, Dana <dpike@example.com>",
                    &[],
                    "Private.",
                    false,
                ),
                "excluded",
                "id:EXC-1",
                None,
                false,
            ),
        ];
        let extra: Vec<(&str, &str, Value)> = earlier
            .iter()
            .map(|(k, s, m, ..)| (*s, k.as_str(), m.clone()))
            .collect();
        let data = data_of(&[], &extra);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (ws, path, _) = setup(root, o, &data);
        // the earlier run, as a binary before the rule wrote it (no `rule` on its automation drops)
        let prev = root.join("runs").join("20300401T160000Z");
        std::fs::create_dir_all(&prev).unwrap();
        let mut items = serde_json::Map::new();
        let mut cands: std::collections::BTreeMap<&str, Vec<Value>> = std::collections::BTreeMap::new();
        for (k, s, _, out, reason, rule, _) in &earlier {
            let mut it = json!({"source": s, "outcome": out});
            if !reason.is_empty() {
                it["reason"] = json!(reason);
            }
            if let Some(r) = rule {
                it["rule"] = json!(r);
            }
            items.insert(k.clone(), it);
            cands.entry(s).or_default().push(json!({"key": k, "last": LAST}));
        }
        let sources: serde_json::Map<String, Value> = cands
            .into_iter()
            .map(|(s, c)| (s.to_string(), json!({"candidates": c, "listed": true})))
            .collect();
        std::fs::write(
            prev.join("state.json"),
            json!({"run_id": "20300401T160000Z", "items": items, "sources": sources}).to_string(),
        )
        .unwrap();
        // the marks moved on since: the earlier items are outside today's window, which opens back to the oldest of them
        let mark = json!({"last_pull": "2030-04-10T00:00:00Z", "seen": []});
        std::fs::write(
            ws.join("config").join("pull_state.json"),
            json!({"version": 1, "sources": {"tickets": mark, "mail": mark}}).to_string(),
        )
        .unwrap();
        let now = "2030-04-12T10:00:00Z";
        let (code, _, err) = daily(&ws, root, &path, now, &["begin"]);
        assert_eq!(code, 0, "begin: {err}");
        let mut offered = std::collections::BTreeSet::new();
        for s in ["tickets", "mail"] {
            let (_, c, _) = daily(&ws, root, &path, now, &["candidates", "--source", s]);
            for x in c["candidates"].as_array().into_iter().flatten() {
                offered.insert(x["key"].as_str().unwrap_or("").to_string());
            }
        }
        for (k, s, _, _, _, _, again) in &earlier {
            if offered.contains(k) != *again {
                bad.push(format!(
                    "world {wi}: {k} offered {} (want {again})",
                    offered.contains(k)
                ));
            }
            if *again {
                let (_, t, err) = daily(&ws, root, &path, now, &["take", "--source", s, "--key", k]);
                if t["items"][0]["outcome"] != json!("written") {
                    bad.push(format!("world {wi}: re-offered {k} taken as {t} {err}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
