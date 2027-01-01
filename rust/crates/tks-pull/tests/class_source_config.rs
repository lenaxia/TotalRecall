//! D19 (ADP-20, ADP-24, ADP-26, ADP-27): the pull configuration was read leniently. A bad `add_kind` failed every `tks add` of its
//! source (so its mark was held every run), a bad `header_source` / `name_prefix` refused every document, a `window`, `label` or
//! `pulled` of the wrong type became the default, a pattern of `skip_sender_patterns` / `skip_mail_rules` / `skip_ticket_rules` was
//! never compiled, a non-string exclusion entry became its Python text, and a site profile `scope` / `name` of the wrong type became
//! the default. The class `class_source_config_is_refused_at_load`: every one of those values is refused when the file is loaded
//! (`load_sources` + `sources`, as `tks daily begin` loads it; `load_config`; `Site::load`), and the refusal names the key, never the
//! value. Variants: every key with a wrong type, an unknown key and, for each pattern key, a pattern that does not compile. Near
//! misses: a valid value of every key, adapters' own top-level keys, a rule's extra keys, an absent key.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // a test fails by panicking

use serde_json::{Value, json};
use std::path::Path;
use tks_pull::{fetch, make_doc, sources};

fn src(extra: &Value) -> Value {
    let mut s =
        json!({"name": "desk", "kind": "ticket", "adapter": {"type": "command", "argv": ["desk-adapter"]}});
    for (k, v) in extra.as_object().unwrap() {
        s[k] = v.clone();
    }
    s
}

/// `pull_sources.json` as `tks daily begin` loads it: the file, its defaults, the sources.
fn load_sources(dir: &Path, cfg: &Value) -> Result<usize, String> {
    std::fs::write(dir.join("pull_sources.json"), cfg.to_string()).unwrap();
    let v = fetch::load_sources(dir).map_err(|e| e.to_string())?;
    sources::sources(&v).map(|s| s.len()).map_err(|e| e.to_string())
}

fn load_excludes(dir: &Path, toml: &str) -> Result<(), String> {
    std::fs::write(dir.join("excludes.toml"), toml).unwrap();
    make_doc::load_config(dir).map(|_| ()).map_err(|e| e.to_string())
}

fn load_site(dir: &Path, v: &Value) -> Result<(), String> {
    let p = dir.join("site.json");
    std::fs::write(&p, v.to_string()).unwrap();
    tks_site::Site::load(&p).map(|_| ()).map_err(|e| e.to_string())
}

/// A refusal must name `key` and must not show `secret` (the value).
fn named(e: &str, key: &str, secret: &str) -> bool {
    e.contains(key) && (secret.is_empty() || !e.contains(secret))
}

#[test]
#[allow(clippy::too_many_lines)] // one table per file
fn class_source_config_is_refused_at_load() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let mut bad: Vec<String> = Vec::new();

    // ---- pull_sources.json, one source: (the keys to add, the key the refusal names, the value it must not show)
    let refused: &[(Value, &str, &str)] = &[
        (json!({"name": 7}), "name", ""),
        (json!({"kind": 3}), "kind", ""),
        (json!({"colour": "teal"}), "colour", ""),
        (json!({"window": 5}), "window", ""),
        (json!({"window": null}), "window", ""),
        (json!({"window": "week"}), "window", ""),
        (json!({"label": 3}), "label", ""),
        (json!({"label": ""}), "label", ""),
        (json!({"label": "two\nlines"}), "label", ""),
        (json!({"pulled": "yes"}), "pulled", ""),
        (json!({"pulled": 1}), "pulled", ""),
        (json!({"pulled": null}), "pulled", ""),
        (json!({"add_kind": "minutes"}), "add_kind", ""),
        (json!({"add_kind": 4}), "add_kind", ""),
        (json!({"add_kind": "email"}), "add_kind", ""),
        (json!({"header_source": "Notes Tool"}), "header_source", ""),
        (json!({"header_source": 5}), "header_source", ""),
        (json!({"header_source": "n".repeat(41)}), "header_source", ""),
        (json!({"name_prefix": "abcde"}), "name_prefix", ""),
        (json!({"name_prefix": "n-t"}), "name_prefix", ""),
        (json!({"name_prefix": 2}), "name_prefix", ""),
        (json!({"folder": 7}), "folder", ""),
        (json!({"folder": ""}), "folder", ""),
        (
            json!({"adapter": {"type": "command", "argv": ["x"], "timeout_seconds": "60"}}),
            "timeout_seconds",
            "",
        ),
    ];
    for (i, (extra, key, secret)) in refused.iter().enumerate() {
        match load_sources(d, &json!({"sources": [src(extra)]})) {
            Ok(_) => bad.push(format!("source {i} {extra}: accepted")),
            Err(e) if !named(&e, key, secret) => {
                bad.push(format!("source {i} {extra}: {e:?} does not name {key}"));
            }
            Err(_) => {}
        }
    }
    let valid: &[Value] = &[
        json!({}),
        json!({"window": "day"}),
        json!({"window": "time", "label": "help desk ticket", "pulled": false}),
        json!({"add_kind": "ticket", "header_source": "notes-tool", "name_prefix": "nt2"}),
        json!({"add_kind": "note", "header_source": "a_b-9"}),
        json!({"folder": "~/tks-inbox/desk", "pulled": true}),
    ];
    for v in valid {
        if let Err(e) = load_sources(d, &json!({"sources": [src(v)]})) {
            bad.push(format!("source {v}: refused {e}"));
        }
    }

    // ---- pull_sources.json, the shared keys the base reads (every other top-level key is the adapters')
    let top_refused: &[(Value, &str, &str)] = &[
        (json!({"design_inbox": 3}), "design_inbox", ""),
        (json!({"owner_login": ["ada"]}), "owner_login", ""),
        (
            json!({"owner_addresses": "ada@example.com"}),
            "owner_addresses",
            "",
        ),
        (json!({"owner_addresses": [1]}), "owner_addresses[0]", ""),
        (json!({"owner_names": [true]}), "owner_names[0]", ""),
        (json!({"owner_user_id": 5}), "owner_user_id", ""),
        (json!({"owner_user_id": ["U7", 5]}), "owner_user_id[1]", ""),
        (
            json!({"skip_sender_patterns": "no-?reply"}),
            "skip_sender_patterns",
            "",
        ),
        (
            json!({"skip_sender_patterns": ["ok", 3]}),
            "skip_sender_patterns[1]",
            "",
        ),
        (
            json!({"skip_sender_patterns": ["no-?reply", "(unclosed-q7"]}),
            "skip_sender_patterns[1]",
            "(unclosed-q7",
        ),
        (
            json!({"skip_mail_rules": {"subject": "x"}}),
            "skip_mail_rules",
            "",
        ),
        (json!({"skip_mail_rules": [3]}), "skip_mail_rules[0]", ""),
        (
            json!({"skip_mail_rules": [{"sender": "x"}]}),
            "skip_mail_rules[0]",
            "",
        ),
        (
            json!({"skip_mail_rules": [{"subject": "[build-q8"}]}),
            "skip_mail_rules[0].subject",
            "[build-q8",
        ),
        (
            json!({"skip_mail_rules": [{"subject": "^x", "sender": "*q9"}]}),
            "skip_mail_rules[0].sender",
            "*q9",
        ),
        (
            json!({"skip_mail_rules": [{"subject": 4}]}),
            "skip_mail_rules[0].subject",
            "",
        ),
        (
            json!({"skip_ticket_rules": [{"title": "^Auto: "}, {"title": "(?P<q10"}]}),
            "skip_ticket_rules[1].title",
            "(?P<q10",
        ),
        (
            json!({"skip_ticket_rules": [{"subject": "^x"}]}),
            "skip_ticket_rules[0]",
            "",
        ),
    ];
    for (i, (cfg, key, secret)) in top_refused.iter().enumerate() {
        match load_sources(d, cfg) {
            Ok(_) => bad.push(format!("top {i} {cfg}: accepted")),
            Err(e) if !named(&e, key, secret) => {
                bad.push(format!("top {i} {cfg}: {e:?} does not name {key}"));
            }
            Err(_) => {}
        }
    }
    let top_valid: &[Value] = &[
        json!({}),
        json!({"design_inbox": "~/inbox", "owner_login": "abrook", "owner_user_id": "U7", "owner_names": ["Ada Brook"]}),
        json!({"owner_user_id": ["U7", "W9"], "owner_addresses": ["ada@example.com"]}),
        json!({"skip_sender_patterns": ["(?i)no-?reply", r"\bbot\b"]}),
        json!({"skip_mail_rules": [{"subject": r"^\[build\]", "sender": r"^builds@example\.com$", "note": 1}]}),
        json!({"skip_ticket_rules": [{"title": "^Auto: "}], "lantern_mail": {"folders": [3], "skip": "(("}}),
    ];
    for v in top_valid {
        if let Err(e) = load_sources(d, v) {
            bad.push(format!("top {v}: refused {e}"));
        }
    }

    // ---- excludes.toml
    let ex_refused: &[(&str, &str, &str)] = &[
        ("ids = [4711]\n", "ids[0]", ""),
        ("phrases = [\"salary band\", true]\n", "phrases[1]", ""),
        ("subjects = [3]\n", "subjects[0]", ""),
        (
            "subjects = ['^Personal:', '(unclosed-e1']\n",
            "subjects[1]",
            "(unclosed-e1",
        ),
        ("[topics]\nminer = 7\n", "topics.miner", ""),
        ("[topics]\nminer = '[xmrig-e2'\n", "topics.miner", "[xmrig-e2"),
        ("[secrets]\nlucky = 7\n", "secrets.lucky", ""),
        ("[secrets]\napi_key = '(?P<e3'\n", "secrets.api_key", "(?P<e3"),
        ("senders = [\"x\"]\n", "senders", ""),
    ];
    for (i, (toml, key, secret)) in ex_refused.iter().enumerate() {
        match load_excludes(d, toml) {
            Ok(()) => bad.push(format!("excludes {i} {toml:?}: accepted")),
            Err(e) if !named(&e, key, secret) => bad.push(format!("excludes {i}: {e:?} does not name {key}")),
            Err(_) => {}
        }
    }
    for toml in [
        "",
        "ids = [\"4711\"]\nphrases = [\"salary band\"]\nsubjects = ['^Personal:']\n",
        "[topics]\nminer = 'xmrig|coin ?miner'\n[secrets]\napi_key = '(?i)api[_-]?key\\s*[:=]'\n",
    ] {
        if let Err(e) = load_excludes(d, toml) {
            bad.push(format!("excludes {toml:?}: refused {e}"));
        }
    }

    // ---- site.json
    let shape = |scope: Value| json!({"version": 1, "object_shapes": [{"slot": "queue", "pattern": "q-[0-9]+", "scope": scope}]});
    let anchor = |name: Value| json!({"version": 1, "anchor_patterns": [{"kind": "ticket", "entity_type": "Project", "pattern": "(QL-[0-9]+)", "name": name}]});
    for (v, key) in [
        (shape(json!(5)), "scope"),
        (shape(json!(null)), "scope"),
        (shape(json!(["all"])), "scope"),
        (anchor(json!(1)), "name"),
        (anchor(json!(false)), "name"),
        (anchor(json!({"camel": true})), "name"),
    ] {
        match load_site(d, &v) {
            Ok(()) => bad.push(format!("site {v}: accepted")),
            Err(e) if !e.contains(key) => bad.push(format!("site {v}: {e:?} does not name {key}")),
            Err(_) => {}
        }
    }
    for v in [
        shape(json!("siblings")),
        shape(json!("all")),
        anchor(json!("slug")),
        anchor(json!("")),
    ] {
        if let Err(e) = load_site(d, &v) {
            bad.push(format!("site {v}: refused {e}"));
        }
    }
    assert!(bad.is_empty(), "D19: {bad:#?}");
}
