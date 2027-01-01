//! D02 and D17 (fix-plan WP02), through the shipped binary: `tks daily begin`, `candidates`, `take` on a temporary workspace whose
//! `tickets` and `mail` sources are a stub command adapter and whose `design` source is a drop folder.
//!
//! Class `class_candidate_listing_never_holds_a_secret` (D02, ADP-17, E2E-F3): a candidate's display fields (title, preview,
//! senders, any field an adapter adds, nested lists and objects included) are screened with the credential redaction and the
//! `excludes.toml` `[secrets]` patterns before the listing is kept in the run directory or printed: the printed listing and every
//! file of the run root hold no secret, `redacted` counts the values replaced, and a candidate whose key holds a secret is dropped
//! as `dropped.secret_key` (take needs the key as listed). Near misses (look-alike words, a token too short for its pattern, a
//! bridge password label in a candidate without a bridge) are left as they are, and a screened candidate can still be taken.
//! 6 worlds (invented names and tokens, years 2029-2031; the secret a pattern token or a meeting-bridge credential; its place title,
//! preview, a sender, a nested list or the key, in varying order; a drop-folder title with a bridge passcode), each with 0 or 30
//! unrelated clean candidates (corpus growth: the result holds as the listing grows).
//!
//! Class `class_fetched_document_matches_its_source` (D17, ADP-5, ADP-4, ADP-13): a fetched document of another kind than its
//! source (or with no kind) is not written: the item is an error naming both kinds, so the mark is held; a document of the right
//! kind gets the source's `header_source` / `name_prefix` when it names none (the `Source:` line and the file name show them) and
//! keeps its own when it does; an owner's `--since` that is no date or ISO time is refused before the adapter runs, and a good one
//! passes.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::similar_names,
    clippy::many_single_char_names
)] // class tests: a test fails by panicking

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tks_sdk::{CreateOptions, OpenOptions, Tks};

/// The stub source adapter: its data (hello sources, listings per source, fetch answers per key) is the JSON file beside it.
const STUB: &str = r#"#!/usr/bin/env python3
import json, os, sys
data = json.load(open(os.path.realpath(sys.argv[0]) + ".json"))
cmd = sys.argv[1]
args = dict(zip(sys.argv[2::2], sys.argv[3::2]))
def out(m):
    print(json.dumps(m), flush=True)
if cmd == "hello":
    out({"type": "hello", "protocol": "tks-source/1", "adapter": "stub", "version": "0",
         "sources": [{"name": n, "kinds": [k], "marks": "window", "until": False} for n, k in data["serves"]]})
elif cmd == "list":
    open(os.path.realpath(sys.argv[0]) + ".since", "a").write(args.get("--since", "") + "\n")
    for c in data["list"].get(args["--source"], []):
        out(dict(c, type="candidate"))
    out({"type": "summary", "dropped": {}, "truncated": False})
else:
    m = data["fetch"].get(args["--key"])
    if m is None:
        out({"type": "error", "code": "refused", "message": "no such item"})
        sys.exit(2)
    out({"type": "document", "meta": m})
"#;

/// D53: the stub adapter's argv. The stub is written 0644 and run as `/bin/sh -c 'exec python3 "$0" "$@"' <stub>`, so no test thread
/// ever executes a file it has just written: a child another thread forked in between still holds the writing descriptor until
/// its own exec, and Linux refuses to execute a file open for writing (ETXTBSY), as in a740136b.
fn stub_argv(stub: &std::path::Path) -> Value {
    json!(["/bin/sh", "-c", "exec python3 \"$0\" \"$@\"", stub])
}

const LAST: &str = "2030-04-02T09:00:00Z";

/// One secret and where it sits.
struct Place {
    /// `title`, `preview`, `senders` (one of the list), `attachments` (a nested list of objects) or `key`
    field: &'static str,
    secret: &'static str,
    /// the text around it
    words: &'static str,
}

struct World {
    /// the `[secrets]` pattern of excludes.toml (name, regex)
    pattern: (&'static str, &'static str),
    places: Vec<Place>,
    /// look-alike strings that must stay as they are
    near: Vec<&'static str>,
    /// the drop folder file's title carries this bridge credential (redacted in the listing)
    drop_title: &'static str,
    drop_secret: &'static str,
    growth: usize,
}

fn worlds() -> Vec<World> {
    vec![
        World {
            pattern: ("quill_token", r"\bqtk_[A-Za-z0-9]{18,}\b"),
            places: vec![
                Place {
                    field: "preview",
                    secret: "qtk_Vb7Rw2Lp9Xz4Mn8Ks3Df",
                    words: "Here is the Wexmoor deploy token",
                },
                Place {
                    field: "title",
                    secret: "qtk_Hd6Tq1Zm8Rc5Wn2Yp7Lb",
                    words: "Fwd: token for Calder sync",
                },
                Place {
                    field: "senders",
                    secret: "qtk_Pw3Ns8Kd1Vx6Bm4Rt9Gq",
                    words: "Orla Fenwick",
                },
            ],
            near: vec!["qtk_short1", "please pass code review of the Wexmoor patch"],
            drop_title: "Halberd retro https://meet.example.com/j/4417?pwd=Zq81Lm",
            drop_secret: "Zq81Lm",
            growth: 0,
        },
        World {
            pattern: ("ember_key", r"\bemb-[0-9a-f]{24}\b"),
            places: vec![
                Place {
                    field: "attachments",
                    secret: "emb-4f1c9a7e2b6d8c3a5e9f1b2c",
                    words: "keys-2030.txt",
                },
                Place {
                    field: "key",
                    secret: "emb-9a8b7c6d5e4f3a2b1c0d9e8f",
                    words: "",
                },
                Place {
                    field: "preview",
                    secret: "7731",
                    words: "Join the Brisk Owl bridge, Meeting ID 88213 Passcode:",
                },
            ],
            near: vec!["emb-12ab", "PIN the Thornby ticket to the board"],
            drop_title: "Ostrava cutover Meeting passcode: 9921",
            drop_secret: "9921",
            growth: 30,
        },
        World {
            pattern: ("sable_secret", r"\bsbl[A-Z0-9]{16,}\b"),
            places: vec![
                Place {
                    field: "senders",
                    secret: "sblQ4W7E2R9T5Y1U3I8O",
                    words: "Jory Penhallow",
                },
                Place {
                    field: "title",
                    secret: "sblZ8X3C6V1B4N7M2K5L",
                    words: "Re: Larkspur access",
                },
            ],
            near: vec!["sbl short", "Password: hunter44 (no bridge here)"],
            drop_title: "Marrow sync https://zoom.us/j/55120?pwd=Hh77Qa",
            drop_secret: "Hh77Qa",
            growth: 30,
        },
        World {
            pattern: ("tern_token", r"\btrn_[a-z0-9]{20,}\b"),
            places: vec![
                Place {
                    field: "key",
                    secret: "trn_k3j5h7g9f1d2s4a6p8o0",
                    words: "",
                },
                Place {
                    field: "attachments",
                    secret: "trn_q1w2e3r4t5y6u7i8o9p0",
                    words: "env-2031.cfg",
                },
                Place {
                    field: "title",
                    secret: "trn_z9x8c7v6b5n4m3l2k1j0",
                    words: "Corrigan rollout",
                },
            ],
            near: vec!["trn_abc", "the tk= field of the Corrigan form"],
            drop_title: "Pellwick review https://webex.com/meet/x?passcode=Ab12Cd",
            drop_secret: "Ab12Cd",
            growth: 0,
        },
        World {
            pattern: ("wren_key", r"\bWRN[0-9]{12}\b"),
            places: vec![
                Place {
                    field: "preview",
                    secret: "WRN202903041122",
                    words: "Login for the Saltmarsh console",
                },
                Place {
                    field: "senders",
                    secret: "WRN203011250934",
                    words: "Tamsin Rook",
                },
            ],
            near: vec!["WRN2029", "Meeting ID: 91234500017"],
            drop_title: "Gorse plan PIN: 662211",
            drop_secret: "662211",
            growth: 30,
        },
        World {
            pattern: ("moth_token", r"\bmth\.[A-Za-z0-9]{22}\b"),
            places: vec![
                Place {
                    field: "title",
                    secret: "mth.Aa1Bb2Cc3Dd4Ee5Ff6Gg7H",
                    words: "Brackenford keys",
                },
                Place {
                    field: "preview",
                    secret: "Qx55Lm",
                    words: "Brisket review bridge https://meet.example.org/j/7 Pwd:",
                },
                Place {
                    field: "key",
                    secret: "mth.Zz9Yy8Xx7Ww6Vv5Uu4Tt3S",
                    words: "",
                },
                Place {
                    field: "attachments",
                    secret: "mth.Kk1Jj2Hh3Gg4Ff5Dd6Ss7A",
                    words: "notes.md",
                },
            ],
            near: vec!["mth.short", "Dial in to the Fennick room"],
            drop_title: "Wickmere sync https://teams.microsoft.com/l/x?pwd=Mm34Nn",
            drop_secret: "Mm34Nn",
            growth: 0,
        },
    ]
}

/// A stand-in candidate with the secret of `p` in its field.
fn candidate(i: usize, p: &Place) -> Value {
    let mut c = json!({"key": format!("m-{i:03}"), "last": LAST, "title": format!("Item {i}"),
                       "preview": "routine note", "senders": ["Ada Brook"]});
    let s = format!("{} {}", p.words, p.secret);
    match p.field {
        "key" => c["key"] = json!(p.secret),
        "senders" => c["senders"] = json!(["Ada Brook", s]),
        "attachments" => {
            c["attachments"] = json!([{"name": p.words, "lines": [format!("token {}", p.secret)]}]);
        }
        f => c[f] = json!(s),
    }
    c
}

fn daily(ws: &Path, root: &Path, path: &str, args: &[&str]) -> (i32, String, String) {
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
        .env("TKS_FIXED_NOW", "2030-04-03T10:00:00Z")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// Every file under `dir` whose bytes hold `needle`.
fn grep(dir: &Path, needle: &str, out: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            grep(&p, needle, out);
        } else if std::fs::read(&p).is_ok_and(|b| b.windows(needle.len()).any(|w| w == needle.as_bytes())) {
            out.push(p.display().to_string());
        }
    }
}

/// A workspace with the stub adapter (data `data`) for `mail` (email) and `tickets` (ticket, `header_source` notes-tool,
/// `name_prefix` nt), a design drop folder, and the excludes `[secrets]` pattern.
fn setup(root: &Path, data: &Value, pattern: (&str, &str)) -> (PathBuf, String, PathBuf) {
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
    std::fs::write(cfg.join("site.json"), r#"{"version": 1}"#).unwrap();
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let stub = bin.join("stub-adapter");
    std::fs::write(
        cfg.join("pull_sources.json"),
        json!({"owner_login": "qvale", "sources": [
            {"name": "mail", "kind": "email", "window": "time", "adapter": {"type": "command", "argv": stub_argv(&stub)}},
            {"name": "tickets", "kind": "ticket", "header_source": "notes-tool", "name_prefix": "nt",
             "adapter": {"type": "command", "argv": stub_argv(&stub)}},
            {"name": "design", "kind": "design_doc", "adapter": {"type": "drop_folder"}, "folder": inbox.to_string_lossy()}
        ]})
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        cfg.join("excludes.toml"),
        format!("[secrets]\n{} = '{}'\n", pattern.0, pattern.1),
    )
    .unwrap();
    std::fs::write(ws.join("tks-agent.toml"), "workspace = \".\"\n").unwrap();
    std::fs::write(&stub, STUB).unwrap();
    std::fs::write(bin.join("stub-adapter.json"), data.to_string()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(ws.join("tks-agent.toml"), std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    (ws, path, inbox)
}

#[test]
fn class_candidate_listing_never_holds_a_secret() {
    let mut bad: Vec<String> = Vec::new();
    for (wi, w) in worlds().iter().enumerate() {
        let tag = format!("world {wi} ({})", w.pattern.0);
        let mut cands: Vec<Value> = w
            .places
            .iter()
            .enumerate()
            .map(|(i, p)| candidate(i, p))
            .collect();
        for (j, n) in w.near.iter().enumerate() {
            cands.push(
                json!({"key": format!("near-{j}"), "last": LAST, "title": n, "preview": format!("about {n}"),
                              "senders": [n]}),
            );
        }
        for g in 0..w.growth {
            cands.push(
                json!({"key": format!("g-{g:02}"), "last": LAST, "title": format!("Gannet drill {g}"),
                              "preview": "weekly notes", "senders": ["Ivo Marsh"]}),
            );
        }
        // the order of the candidates varies by world
        let r = wi % cands.len();
        cands.rotate_left(r);
        let data = json!({"serves": [["mail", "email"], ["tickets", "ticket"]], "list": {"mail": cands},
            "fetch": {"near-0": {"kind": "email", "external_key": "near-0", "subject": "near", "from": "Ada Brook <ada@example.com>",
                                 "received_at": LAST, "messages": [{"from": "Ada Brook <ada@example.com>", "date": LAST, "text": "plain note"}]}}});
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (ws, path, inbox) = setup(root, &data, w.pattern);
        std::fs::write(
            inbox.join(format!("plan-{wi}.md")),
            format!(
                "Title: {}\n\nThe plan moves the rota to Thursdays.\n",
                w.drop_title
            ),
        )
        .unwrap();
        // the drop folder lists by modification time: the file is new as of the run's clock
        std::fs::File::options()
            .write(true)
            .open(inbox.join(format!("plan-{wi}.md")))
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_901_354_400))
            .unwrap();
        let (code, out, err) = daily(&ws, root, &path, &["begin", "--max-items", "500"]);
        if code != 0 {
            bad.push(format!("{tag}: begin exit {code}: {out} {err}"));
            continue;
        }
        let since = ["--since", "2030-03-01T00:00:00Z"];
        let (code, mail, err) = daily(
            &ws,
            root,
            &path,
            &[&["candidates", "--source", "mail"][..], &since].concat(),
        );
        let (dcode, design, derr) = daily(
            &ws,
            root,
            &path,
            &[&["candidates", "--source", "design"][..], &since].concat(),
        );
        if code != 0 || dcode != 0 {
            bad.push(format!("{tag}: candidates exit {code}/{dcode}: {err} {derr}"));
            continue;
        }
        let m: Value = serde_json::from_str(&mail).unwrap_or(Value::Null);
        let d: Value = serde_json::from_str(&design).unwrap_or(Value::Null);
        // no secret in what was printed, nor in any file the run wrote
        let mut secrets: Vec<&str> = w.places.iter().map(|p| p.secret).collect();
        secrets.push(w.drop_secret);
        for s in &secrets {
            let needle = *s;
            if mail.contains(needle) || design.contains(needle) {
                bad.push(format!("{tag}: {needle} printed in the listing"));
            }
            let mut hits = Vec::new();
            grep(&root.join("runs"), needle, &mut hits);
            grep(&ws, needle, &mut hits);
            if !hits.is_empty() {
                bad.push(format!("{tag}: {needle} kept in {hits:?}"));
            }
        }
        // the counts: one value replaced per display-field secret, the key secrets dropped
        let keyed = w.places.iter().filter(|p| p.field == "key").count();
        let shown = w.places.len() - keyed;
        if m["redacted"] != json!(shown) {
            bad.push(format!("{tag}: mail redacted {} (want {shown})", m["redacted"]));
        }
        let sk = m["dropped"]["secret_key"].as_u64().unwrap_or(0);
        if sk != keyed as u64 {
            bad.push(format!("{tag}: dropped.secret_key {sk} (want {keyed})"));
        }
        if d["redacted"] != json!(1) {
            bad.push(format!(
                "{tag}: design redacted {} (want 1): {design}",
                d["redacted"]
            ));
        }
        let n = m["candidates"].as_array().map_or(0, Vec::len);
        let want = w.places.len() - keyed + w.near.len() + w.growth;
        if n != want {
            bad.push(format!("{tag}: {n} mail candidates (want {want})"));
        }
        // the run state keeps the count and the dropped reason
        let runs: Vec<PathBuf> = std::fs::read_dir(root.join("runs"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join("state.json").is_file())
            .collect();
        let st: Value =
            serde_json::from_str(&std::fs::read_to_string(runs[0].join("state.json")).unwrap()).unwrap();
        if st["sources"]["mail"]["redacted"] != json!(shown)
            || st["sources"]["mail"]["dropped_by_list"]["secret_key"]
                .as_u64()
                .unwrap_or(0)
                != keyed as u64
        {
            bad.push(format!("{tag}: run state {}", st["sources"]["mail"]));
        }
        // near misses untouched, and the placeholder is where the secrets were
        for nm in &w.near {
            if !mail.contains(nm) {
                bad.push(format!("{tag}: near miss {nm:?} changed"));
            }
        }
        if shown > 0 && !mail.contains("[REDACTED]") {
            bad.push(format!("{tag}: no [REDACTED] in the listing"));
        }
        // a screened listing is still taken by its keys
        let (code, take, err) = daily(&ws, root, &path, &["take", "--source", "mail", "--key", "near-0"]);
        if code != 0 || !take.contains("\"written\"") {
            bad.push(format!("{tag}: take near-0 exit {code}: {take} {err}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// One fetch case: the kind the stub answers, whether the meta names its own `header_source`, and the outcome expected.
struct Fetch {
    kind: Option<&'static str>,
    own: bool,
    written: bool,
}

#[test]
fn class_fetched_document_matches_its_source() {
    let cases = [
        Fetch {
            kind: Some("email"),
            own: false,
            written: false,
        },
        Fetch {
            kind: None,
            own: false,
            written: false,
        },
        Fetch {
            kind: Some("email"),
            own: true,
            written: false,
        },
        Fetch {
            kind: Some("ticket"),
            own: false,
            written: true,
        },
        Fetch {
            kind: Some("ticket"),
            own: true,
            written: true,
        },
        Fetch {
            kind: Some("Ticket"),
            own: false,
            written: false,
        },
    ];
    let subjects = [
        "Rotate the Calder cert",
        "Wexmoor quota",
        "Larkspur access",
        "Ostrava cutover",
        "Gorse plan",
        "Thornby rota",
    ];
    let mut list = Vec::new();
    let mut fetch = serde_json::Map::new();
    for (i, c) in cases.iter().enumerate() {
        let key = format!("tk-{:03}", 201 + i);
        list.push(json!({"key": key, "last": format!("2030-04-02T0{i}:00:00Z"), "title": subjects[i]}));
        let mut m = json!({"external_key": key, "subject": subjects[i], "from": "Brook, Ada <ada.brook@example.com>",
            "requester": "Brook, Ada <ada.brook@example.com>", "assignee": "Vale, Rowan <rowan.vale@example.com>",
            "description": format!("{} by 2030-04-09.", subjects[i]), "entries": [],
            "received_at": format!("2030-04-02T0{i}:00:00Z"), "url": format!("https://tickets.example.com/{key}")});
        if let Some(k) = c.kind {
            m["kind"] = json!(k);
        }
        // a document of another kind is a valid document of its own kind, so only the source check stops it
        if c.kind == Some("email") {
            m["messages"] = json!([{"from": "Brook, Ada <ada.brook@example.com>", "date": m["received_at"],
                                    "text": format!("{} by 2030-04-09.", subjects[i])}]);
        }
        if c.own {
            m["header_source"] = json!("own-tool");
            m["name_prefix"] = json!("ow");
        }
        fetch.insert(key, m);
    }
    let data = json!({"serves": [["mail", "email"], ["tickets", "ticket"]], "list": {"tickets": list}, "fetch": fetch});
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (ws, path, _) = setup(root, &data, ("none", r"\bnever_[0-9]{40}\b"));
    let mut bad: Vec<String> = Vec::new();
    let (code, out, err) = daily(&ws, root, &path, &["begin"]);
    assert_eq!(code, 0, "begin: {out} {err}");
    // ADP-13: a bad --since never reaches the adapter
    for s in ["last week", "2030/03/01", "--key", "0301"] {
        let (code, out, err) = daily(
            &ws,
            root,
            &path,
            &["candidates", "--source", "tickets", "--since", s],
        );
        if code != 2 || !format!("{out}{err}").contains("is not a date or an ISO time") {
            bad.push(format!("--since {s:?}: exit {code} {out} {err}"));
        }
    }
    let asked = std::fs::read_to_string(root.join("bin").join("stub-adapter.since")).unwrap_or_default();
    if !asked.is_empty() {
        bad.push(format!("the adapter was asked with {asked:?}"));
    }
    let (code, out, err) = daily(
        &ws,
        root,
        &path,
        &["candidates", "--source", "tickets", "--since", "2030-04-01"],
    );
    assert_eq!(code, 0, "candidates: {out} {err}");
    let keys: Vec<String> = (0..cases.len()).map(|i| format!("tk-{:03}", 201 + i)).collect();
    let mut args = vec!["take", "--source", "tickets"];
    for k in &keys {
        args.extend(["--key", k.as_str()]);
    }
    let (code, out, err) = daily(&ws, root, &path, &args);
    assert_eq!(code, 0, "take: {out} {err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    let runs: Vec<PathBuf> = std::fs::read_dir(root.join("runs"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("state.json").is_file())
        .collect();
    let st: Value =
        serde_json::from_str(&std::fs::read_to_string(runs[0].join("state.json")).unwrap()).unwrap();
    for (i, c) in cases.iter().enumerate() {
        let it = &v["items"][i];
        let tag = format!("case {i} (kind {:?}, own {})", c.kind, c.own);
        if c.written {
            if it["outcome"] != "written" {
                bad.push(format!("{tag}: {it}"));
                continue;
            }
            let file = st["items"][&keys[i]]["doc_file"]
                .as_str()
                .unwrap_or("")
                .to_string();
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            let name = Path::new(&file)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let (src, pre) = if c.own {
                ("own-tool", "ow-")
            } else {
                ("notes-tool", "nt-")
            };
            if !text.contains(&format!("Source: {src}")) || !name.starts_with(pre) {
                bad.push(format!(
                    "{tag}: {name} {}",
                    text.lines().take(3).collect::<Vec<_>>().join(" | ")
                ));
            }
        } else {
            let e = it["error"].as_str().unwrap_or("");
            if it["outcome"] != "error" || !e.contains("is not the source's kind \"ticket\"") {
                bad.push(format!("{tag}: {it}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// D44, class `class_iso_times_out_of_range_are_refused_never_panic` (CLI): `tks daily candidates --since` with an
/// out-of-range month, day or time exits 2 with the D17 refusal (never exit 101, a panic), and never reaches the adapter; the
/// near-misses (a leap day, the last second of a year) list.
#[test]
fn class_iso_times_out_of_range_are_refused_never_panic() {
    let list = vec![json!({"key": "tk-301", "last": "2030-04-02T01:00:00Z", "title": "Fernhill rota"})];
    let data =
        json!({"serves": [["mail", "email"], ["tickets", "ticket"]], "list": {"tickets": list}, "fetch": {}});
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (ws, path, _) = setup(root, &data, ("none", r"\bnever_[0-9]{40}\b"));
    let (code, out, err) = daily(&ws, root, &path, &["begin"]);
    assert_eq!(code, 0, "begin: {out} {err}");
    let mut bad: Vec<String> = Vec::new();
    for s in [
        "2026-13-45",
        "2026-02-30T00:00:00Z",
        "2030-00-10",
        "2030-99-01T08:00:00Z",
        "2030-05-32",
        "2029-02-29",
        "2031-04-31T10:00:00+02:00",
        "2030-06-15T24:00:00Z",
        "2030-06-15T23:60:00Z",
        "2030-06-15T23:59:60Z",
    ] {
        let (code, out, err) = daily(
            &ws,
            root,
            &path,
            &["candidates", "--source", "tickets", "--since", s],
        );
        let said = format!("{out}{err}");
        if code != 2 || !said.contains("is not a date or an ISO time") || !said.contains(s) {
            bad.push(format!("--since {s:?}: exit {code} {out} {err}"));
        }
    }
    let asked = std::fs::read_to_string(root.join("bin").join("stub-adapter.since")).unwrap_or_default();
    if !asked.is_empty() {
        bad.push(format!("the adapter was asked with {asked:?}"));
    }
    for s in ["2028-02-29", "2030-12-31T23:59:59Z"] {
        let (code, out, err) = daily(
            &ws,
            root,
            &path,
            &["candidates", "--source", "tickets", "--since", s],
        );
        if code != 0 {
            bad.push(format!("--since {s:?} (a real time): exit {code} {out} {err}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
