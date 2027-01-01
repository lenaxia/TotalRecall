//! `tks registry_events | split | merge | alias_guard ...` = `python3 -m tks.registry_events | tks.split | tks.alias_guard ...` (package c): the
//! registry log (`list`, `migrate`), entity splits (`apply`, `undo`, `list`), merges (`apply`, `undo`, `list`; ED-2) and alias removals
//! (`check`, `remove`, `undo`, `list`). The parsers of `registry_events`, `split` and `alias_guard` are the reference's
//! (`data/{registry_events,split,alias_guard}.json`, `rust/tools/gen_cli_spec.py`), so usage, help and error texts are byte-identical.
//! merge has no Python reference: `data/merge.json` is kept by hand in the same form (no generator writes it; G-2, debt4-fix), and
//! the apply's usage line is read from it. A refusal of `split` / `alias_guard` prints `CODE: CODE: message` and exits 2, as the
//! reference does; any other failure ends as the reference's last traceback line (exit 1).

use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;
use tks_core::CollectBTree;

use serde_json::{Map, Value, json};
use tks_core::pyval::{py_repr, py_repr_str};
use tks_workspace::Workspace;

const REGISTRY_EVENTS: &str = include_str!(concat!(env!("OUT_DIR"), "/registry_events.json"));
const SPLIT: &str = include_str!(concat!(env!("OUT_DIR"), "/split.json"));
const ALIAS_GUARD: &str = include_str!(concat!(env!("OUT_DIR"), "/alias_guard.json"));
const MERGE: &str = include_str!(concat!(env!("OUT_DIR"), "/merge.json"));

fn say(s: &str) {
    let _ = writeln!(std::io::stdout().lock(), "{s}");
}

/// An uncaught exception of the reference: its traceback's last line.
struct Uncaught(String);

impl From<tks_core::Error> for Uncaught {
    fn from(e: tks_core::Error) -> Self {
        Self(format!("TksError: {}: {}", e.code.as_str(), e.message))
    }
}

fn workspace(ns: &Map<String, Value>) -> Result<Workspace, Uncaught> {
    if let Some(w) = ns.get("workspace").and_then(Value::as_str) {
        return Ok(Workspace::open(Path::new(w), false, None)?);
    }
    let env: std::collections::BTreeMap<String, String> = std::env::vars().collect_btree();
    let cwd = std::env::current_dir().map_err(|e| Uncaught(format!("OSError: {e}")))?;
    Ok(Workspace::from_env(&cwd, &env)?)
}

/// Does `cmd` of `tks split` / `tks alias_guard` take the workspace lock? Every command but a dry run (`apply` / `remove` with
/// `--dry-run`, which computes and rolls back), as merge, rebind-facts and staged already did (D3F-9; debt-pass4 W-2, debt7 D8F-8).
/// The lock's wait and poll stay the reference's (120 s, 0.05 s).
fn takes_lock(cmd: &str, ns: &Map<String, Value>) -> bool {
    !(matches!(cmd, "apply" | "remove") && ns_flag(ns, "dry_run"))
}

/// `seed.open_store(ws)`: the database with the seed and the registry log replayed.
fn open_seeded(ws: &Workspace) -> Result<tks_store::SqliteStore, Uncaught> {
    let st = ws.open_store_raw(false)?;
    tks_engine::seed::seed(&st, &ws.corpus_dir)?;
    Ok(st)
}

fn text(v: Option<&Value>) -> String {
    v.filter(|x| tks_core::pyval::truthy(x))
        .map(tks_core::pyval::py_str)
        .unwrap_or_default()
}

fn strs(ns: &Map<String, Value>, k: &str) -> Vec<String> {
    ns.get(k)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

fn run_with(
    spec: &'static str,
    args: &[String],
    go: fn(&Map<String, Value>) -> Result<u8, Uncaught>,
) -> ExitCode {
    let tree: Value = tks_core::json::parse_str(spec).unwrap_or(Value::Null);
    let ns = match crate::argparse::parse(&tree, args) {
        crate::argparse::Parsed::Exit { code, stdout, stderr } => {
            let _ = std::io::stdout().lock().write_all(stdout.as_bytes());
            let _ = std::io::stderr().lock().write_all(stderr.as_bytes());
            return ExitCode::from(code);
        }
        crate::argparse::Parsed::Args(ns) => ns,
    };
    match go(&ns) {
        Ok(c) => ExitCode::from(c),
        Err(Uncaught(line)) => {
            eprintln!("{}", tks_core::cli::error_line(&line));
            ExitCode::from(1)
        }
    }
}

/// `tks registry_events [--workspace DIR] migrate [--dry-run] | list [--status S] [--all] [-n N]`.
pub fn registry_events(args: &[String]) -> ExitCode {
    run_with(REGISTRY_EVENTS, args, |ns| {
        let ws = workspace(ns)?;
        if ns.get("cmd").and_then(Value::as_str) == Some("migrate") {
            let _lock = ws.lock(120.0, 0.05)?;
            let st = ws.open_store_raw(false)?;
            let rep = tks_review::ops::migrate_workspace(&st, &ws, ns_flag(ns, "dry_run"))?;
            say(&tks_core::pyjson::dumps_indent(&rep, 1));
            return Ok(u8::from(
                rep.get("statedump_equal").is_some_and(|v| v == &json!(false)),
            ));
        }
        let events = tks_registry::log::read(&ws.registry_log(), false)?;
        let limit = ns.get("n").and_then(Value::as_i64).unwrap_or(20);
        let status = ns.get("status").and_then(Value::as_str).filter(|s| !s.is_empty());
        let all = ns_flag(ns, "all");
        // the reference slices with a negative limit too (`rows[0:n]`)
        let total = events.len();
        let lim = if limit >= 0 {
            usize::try_from(limit).unwrap_or(usize::MAX)
        } else {
            total.saturating_sub(usize::try_from(-limit).unwrap_or(0))
        };
        let page = tks_registry::events::listing(&events, status, None, all, lim, 0);
        for r in page["events"].as_array().map_or(&[][..], Vec::as_slice) {
            let st = tks_core::pyval::py_str(&r["status"]);
            say(&format!(
                "{}  line {:>6}  {:<14} {:<30} {:<30} {}{}",
                r["event_id"].as_str().unwrap_or(""),
                r["line"].as_u64().unwrap_or(0),
                st,
                text(r.get("entity_id")),
                text(r.get("surface")),
                r.get("decided_at")
                    .filter(|v| tks_core::pyval::truthy(v))
                    .map_or_else(|| "-".to_string(), tks_core::pyval::py_str),
                if r["reverted"] == json!(true) {
                    "  REVERTED"
                } else {
                    ""
                }
            ));
        }
        Ok(0)
    })
}

fn refusal(e: &tks_core::Error) -> u8 {
    eprintln!("{}: {}: {}", e.code.as_str(), e.code.as_str(), e.message);
    2
}

/// `tks split [--workspace DIR] apply --from E --new-id N --name X --type T --alias A... --reason R [--evidence DOC=QUOTE]... [--dry-run]
/// [--allow-unspecific] | undo SPLIT_ID [--force] | list`.
pub fn split(args: &[String]) -> ExitCode {
    run_with(SPLIT, args, |ns| {
        let ws = workspace(ns)?;
        let cmd = ns.get("cmd").and_then(Value::as_str).unwrap_or_default();
        if cmd == "list" {
            for (_ln, ev) in tks_registry::split::events(&ws.registry_log(), false)? {
                say(&format!(
                    "{}  {} -> {} ({})  aliases={}  {}",
                    text(ev.get("split_id")),
                    text(ev.get("entity_id")),
                    text(ev.get("new_entity_id")),
                    text(ev.get("kind")),
                    py_repr(ev.get("aliases").unwrap_or(&Value::Null)),
                    tks_core::pyval::py_str(ev.get("decided_at").unwrap_or(&Value::Null))
                ));
            }
            return Ok(0);
        }
        let _lock = if takes_lock(cmd, ns) {
            Some(ws.lock(120.0, 0.05)?)
        } else {
            None
        };
        let st = open_seeded(&ws)?;
        let flag = |k: &str| ns_flag(ns, k);
        let res = if cmd == "apply" {
            let evidence: Vec<Value> = strs(ns, "evidence")
                .iter()
                .filter_map(|e| e.split_once('=').map(|(d, q)| json!({"doc": d, "quote": q})))
                .collect();
            let mut a = Map::new();
            for (k, src) in [
                ("entity_id", "source"),
                ("new_entity_id", "new_id"),
                ("name", "name"),
                ("type", "type"),
                ("reason", "reason"),
            ] {
                a.insert(k.into(), ns.get(src).cloned().unwrap_or(Value::Null));
            }
            a.insert("aliases".into(), json!(strs(ns, "alias")));
            a.insert("evidence".into(), Value::Array(evidence));
            a.insert("dry_run".into(), json!(flag("dry_run")));
            a.insert("allow_unspecific".into(), json!(flag("allow_unspecific")));
            tks_review::ops::entities_split(&st, &ws, &a)
        } else {
            tks_registry::split::undo(
                &st,
                &ws.registry_log(),
                ns.get("split_id").and_then(Value::as_str).unwrap_or(""),
                flag("force"),
            )
        };
        match res {
            Ok(v) => {
                say(&tks_core::pyjson::dumps_indent(&v, 2));
                Ok(0)
            }
            Err(e) => Ok(refusal(&e)),
        }
    })
}

/// `tks split ...` or `tks merge ...`: one dispatch arm of `main` for both, which keeps `main` within clippy's `too_many_lines`
/// (100; two arms make it 101, measured by debt7 D8F-5, debt-pass4 G-1).
pub fn split_or_merge(cmd: &str, args: &[String]) -> ExitCode {
    if cmd == "merge" { merge(args) } else { split(args) }
}

/// The `kind` of a merge undo file (ED-6, the D3F-9 convention).
pub const MERGE_UNDO_KIND: &str = "tks-merge-undo";

/// `tks merge [--workspace DIR] apply --from E --into T --reason R [--evidence DOC=QUOTE]... (--dry-run | --undo-file FILE) |
/// undo FILE [--force] | undo --id MERGE_ID [--force] | list` (ent-dupes ED-2, ED-6): two entities that name one thing become one,
/// reversibly. The undo file follows D3F-7..D3F-9: an existing path is refused before the transaction, the file is written
/// atomically before the commit (a failed write rolls the merge back), it carries `kind` / `version` / `workspace` / `at`, and an
/// undo refuses a file of another kind, a saved dry run and a file written for another workspace (a merge id is the same on a copy
/// and on live). Apply and undo take `ws.lock(60, 0.5)`. Exit 0 ok, 1 a refusal or a runtime error, 2 a usage error.
pub fn merge(args: &[String]) -> ExitCode {
    run_with(MERGE, args, |ns| {
        let ws = workspace(ns)?;
        let cmd = ns.get("cmd").and_then(Value::as_str).unwrap_or_default();
        if cmd == "list" {
            for (_ln, ev) in tks_registry::merge::events(&ws.registry_log())? {
                say(&format!(
                    "{}  {} -> {} ({})  rows={}  facts={}  {}",
                    text(ev.get("merge_id")),
                    text(ev.get("entity_id")),
                    text(ev.get("into_entity_id")),
                    text(ev.get("kind")),
                    ev.get("rebound_rows")
                        .and_then(Value::as_array)
                        .map_or(0, Vec::len),
                    ev.get("rebound_facts")
                        .and_then(Value::as_array)
                        .map_or(0, Vec::len),
                    tks_core::pyval::py_str(ev.get("decided_at").unwrap_or(&Value::Null))
                ));
            }
            return Ok(0);
        }
        if cmd == "apply" {
            merge_apply(ns, &ws)
        } else {
            merge_undo(ns, &ws)
        }
    })
}

/// A `store_true` flag of the parsed namespace (one copy for every command here; debt-pass4 G-1).
fn ns_flag(ns: &Map<String, Value>, k: &str) -> bool {
    ns.get(k).is_some_and(|v| v == &json!(true))
}

fn ns_str(ns: &Map<String, Value>, k: &str) -> String {
    ns.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

/// The usage text of `tks merge apply`, from the hand-kept spec `data/merge.json` (G-2).
fn merge_apply_usage() -> String {
    let tree: Value = tks_core::json::parse_str(MERGE).unwrap_or(Value::Null);
    tree["actions"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|a| a["parsers"]["apply"]["usage"].as_str())
        .unwrap_or_default()
        .to_string()
}

/// An undo-file refusal of `tks merge` (an existing `--undo-file`, a file of another kind, workspace or none): printed like every
/// other merge refusal ([`merge_refusal`]), with the code `INVALID_REQUEST` (W-3).
fn merge_refused(m: &str) -> u8 {
    merge_refusal(&tks_core::Error::new(tks_core::ErrorCode::InvalidRequest, m))
}

fn ws_root(ws: &Workspace) -> std::path::PathBuf {
    ws.root.clone().unwrap_or_else(|| ws.db_path.clone())
}

/// `tks merge apply ...` (ED-2, ED-6).
fn merge_apply(ns: &Map<String, Value>, ws: &Workspace) -> Result<u8, Uncaught> {
    let (flag, g) = (|k: &str| ns_flag(ns, k), |k: &str| ns_str(ns, k));
    let root = ws_root(ws);
    let refused = |m: String| Ok(merge_refused(&m));
    let undo_path = ns.get("undo_file").and_then(Value::as_str).map(str::to_string);
    let dry = flag("dry_run");
    let usage = merge_apply_usage();
    match crate::undo_file::mode(dry, undo_path.as_deref(), &usage) {
        Err(crate::undo_file::Fail::Usage(m)) => {
            eprintln!("tks merge: {m}");
            return Ok(2);
        }
        Err(crate::undo_file::Fail::Refused(m)) => return refused(m),
        Ok(_) => {}
    }
    if let Some(u) = undo_path.as_deref()
        && let Err(crate::undo_file::Fail::Refused(m) | crate::undo_file::Fail::Usage(m)) =
            crate::undo_file::refuse_existing(u)
    {
        return refused(m);
    }
    let _lock = if dry { None } else { Some(ws.lock(60.0, 0.5)?) };
    let st = open_seeded(ws)?;
    let evidence: Vec<Value> = strs(ns, "evidence")
        .iter()
        .filter_map(|e| e.split_once('=').map(|(d, q)| json!({"doc": d, "quote": q})))
        .collect();
    let (from, into, reason) = (g("source"), g("into"), g("reason"));
    let mut sink = |out: &Value| -> Result<(), tks_core::Error> {
        let Some(u) = undo_path.as_deref() else {
            return Ok(());
        };
        crate::undo_file::write_new(u, &crate::undo_file::with_header(MERGE_UNDO_KIND, &root, out))
            .map_err(|m| tks_core::Error::new(tks_core::ErrorCode::InvalidRequest, m))
    };
    let res = tks_registry::merge::apply_with(
        &st,
        &ws.registry_log(),
        &tks_registry::merge::MergeRequest {
            from: &from,
            into: &into,
            reason: &reason,
            evidence,
            dry_run: dry,
        },
        &mut sink,
    );
    match res {
        Ok(v) => {
            say(&tks_core::pyjson::dumps_indent(&v, 2));
            if let Some(note) = kept_note(&v) {
                eprintln!("{note}");
            }
            if let Some(u) = undo_path.as_deref() {
                eprintln!(
                    "undo: tks merge --workspace {} undo {u}   (undo later merges and splits of these entities first, newest first)",
                    root.display()
                );
            }
            Ok(0)
        }
        Err(e) => Ok(merge_refusal(&e)),
    }
}

/// The stderr note of a merge that keeps referenced duplicate facts on the source id (ED-2; debt-pass4 M-5, D8F-6): `None` when
/// `facts_kept` is empty, so every merge that keeps none prints what it printed before.
fn kept_note(out: &Value) -> Option<String> {
    let kept = out
        .get("facts_kept")
        .and_then(Value::as_array)
        .filter(|k| !k.is_empty())?;
    let ids: Vec<String> = kept.iter().map(|k| text(k.get("fact_id"))).collect();
    Some(format!(
        "note: {} referenced duplicate fact(s) stay on {} ({}): after the merge they name an id that resolves only as an alias of {}",
        kept.len(),
        text(out.get("from")),
        ids.join(", "),
        text(out.get("into"))
    ))
}

/// `tks merge undo FILE | undo --id MERGE_ID` (ED-2, ED-6).
fn merge_undo(ns: &Map<String, Value>, ws: &Workspace) -> Result<u8, Uncaught> {
    let (flag, g) = (|k: &str| ns_flag(ns, k), |k: &str| ns_str(ns, k));
    let root = ws_root(ws);
    let refused = |m: String| Ok(merge_refused(&m));
    let target = g("target");
    let merge_id = if flag("by_id") {
        target
    } else {
        let doc = match crate::undo_file::read_undo(&target, MERGE_UNDO_KIND, &root) {
            Ok(d) => d,
            Err(crate::undo_file::Fail::Refused(m) | crate::undo_file::Fail::Usage(m)) => {
                return refused(m);
            }
        };
        if doc.get("kind").is_none() {
            return refused(format!(
                "{target}: no kind {MERGE_UNDO_KIND:?}: not a merge undo file"
            ));
        }
        match doc.get("merge_id").and_then(Value::as_str) {
            Some(m) => m.to_string(),
            None => return refused(format!("{target}: no merge_id")),
        }
    };
    let _lock = ws.lock(60.0, 0.5)?;
    let st = open_seeded(ws)?;
    match tks_registry::merge::undo(&st, &ws.registry_log(), &merge_id, flag("force")) {
        Ok(v) => {
            say(&tks_core::pyjson::dumps_indent(&v, 2));
            Ok(0)
        }
        Err(e) => Ok(merge_refusal(&e)),
    }
}

/// A merge refusal, of either kind (the registry's error or an undo-file refusal): `tks merge: CODE: message` on stderr, exit 1 (a
/// usage error is `tks merge: message`, exit 2; D3F-9's convention). debt-pass4 W-3: one form for both kinds; split and `alias_guard` keep
/// the reference's `CODE: CODE: message`, exit 2 ([`refusal`]).
fn merge_refusal(e: &tks_core::Error) -> u8 {
    eprintln!("tks merge: {}: {}", e.code.as_str(), e.message);
    1
}

/// `tks alias_guard [--workspace DIR] check [--entity E] | remove --entity E --alias A... --reason R [--dry-run] | undo REMOVAL_ID | list`.
pub fn alias_guard(args: &[String]) -> ExitCode {
    run_with(ALIAS_GUARD, args, |ns| {
        let ws = workspace(ns)?;
        let cmd = ns.get("cmd").and_then(Value::as_str).unwrap_or_default();
        let entity = ns.get("entity").and_then(Value::as_str);
        match cmd {
            "list" => {
                for (_ln, ev) in tks_registry::alias_guard::events(&ws.registry_log(), false)? {
                    say(&format!(
                        "{}  {}  aliases={}  {}",
                        text(ev.get("removal_id")),
                        text(ev.get("entity_id")),
                        py_repr(ev.get("aliases").unwrap_or(&Value::Null)),
                        tks_core::pyval::py_str(ev.get("decided_at").unwrap_or(&Value::Null))
                    ));
                }
                return Ok(0);
            }
            "check" => {
                let st = ws.open_store_raw(true)?;
                let rows = tks_registry::alias_guard::unspecific(
                    &st,
                    ws.root.as_deref(),
                    Some(&ws.corpus_dir),
                    entity,
                )?;
                for (eid, t, a, why) in &rows {
                    say(&format!("{eid:40} {t:8} {:28} {why}", py_repr_str(a)));
                }
                let g = tks_registry::alias_guard::guard_for(ws.root.as_deref(), Some(&ws.corpus_dir));
                let src = if g.sources.is_empty() {
                    "built-in list only".to_string()
                } else {
                    g.sources.join(", ")
                };
                say(&format!(
                    "{} alias(es) the guard would refuse (word sources: {src})",
                    rows.len()
                ));
                // E-1: forms of two entities that fold to one name (ED-3's rule; reported, never refused)
                let hits: Vec<_> = tks_registry::collisions::all_collisions(&st)?
                    .into_iter()
                    .filter(|(a, c)| entity.is_none_or(|e| e == a || e == c.entity_id))
                    .collect();
                // printed only when there is one: a registry without collisions prints the reference's output unchanged
                if hits.is_empty() {
                    return Ok(0);
                }
                say("collisions:");
                for (a, c) in &hits {
                    say(&format!(
                        "{a:40} {:28} {:40} {:28} {}",
                        py_repr_str(&c.form),
                        c.entity_id,
                        py_repr_str(&c.other_form),
                        c.folded
                    ));
                }
                say(&format!(
                    "{} folded-name collision(s) between two entities",
                    hits.len()
                ));
                return Ok(0);
            }
            _ => {}
        }
        let _lock = if takes_lock(cmd, ns) {
            Some(ws.lock(120.0, 0.05)?)
        } else {
            None
        };
        let st = open_seeded(&ws)?;
        let res = if cmd == "remove" {
            let mut a = Map::new();
            a.insert("entity_id".into(), json!(entity));
            a.insert("aliases".into(), json!(strs(ns, "alias")));
            a.insert("reason".into(), ns.get("reason").cloned().unwrap_or(Value::Null));
            a.insert("dry_run".into(), json!(ns_flag(ns, "dry_run")));
            tks_review::ops::entities_alias_remove(&st, &ws, &a)
        } else {
            tks_registry::alias_guard::undo(
                &st,
                &ws.registry_log(),
                ns.get("removal_id").and_then(Value::as_str).unwrap_or(""),
            )
        };
        match res {
            Ok(v) => {
                say(&tks_core::pyjson::dumps_indent(&v, 2));
                Ok(0)
            }
            Err(e) => Ok(refusal(&e)),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ns(cmd: &str, dry: bool) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("cmd".into(), json!(cmd));
        m.insert("dry_run".into(), json!(dry));
        m
    }

    /// W-2 (D8F-8), class `class_w2_a_dry_run_takes_no_workspace_lock`: a dry run of `split apply` or `alias_guard remove` does not
    /// wait for the workspace lock. End to end with the lock held by another handle: six dry runs (split and `alias_guard`, unknown and
    /// odd entities, with evidence) end with their own refusal (exit 2), not a lock timeout (exit 1 after 120 s). Near misses (the
    /// table): a real apply or remove, an undo, a `list` / `check` (which never reach the lock), and a `dry_run` flag on an undo.
    #[test]
    #[allow(clippy::unwrap_used, clippy::too_many_lines)] // a class test fails by panicking; one table and six runs
    fn class_w2_a_dry_run_takes_no_workspace_lock() {
        for (cmd, dry, want) in [
            ("apply", true, false),
            ("remove", true, false),
            ("apply", false, true),
            ("remove", false, true),
            ("undo", false, true),
            ("undo", true, true),
        ] {
            assert_eq!(takes_lock(cmd, &ns(cmd, dry)), want, "{cmd} dry={dry}");
        }
        assert!(takes_lock("apply", &Map::new()), "no flag is not a dry run");
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("ws");
        drop(
            tks_sdk::Tks::create(
                &root,
                &tks_sdk::CreateOptions::default(),
                &tks_sdk::OpenOptions::default(),
            )
            .unwrap(),
        );
        let ws = Workspace::open(&root, false, None).unwrap();
        let held = ws.lock(5.0, 0.05).unwrap();
        assert!(
            ws.lock(0.0, 0.05).is_err(),
            "a second handle cannot take the held lock"
        );
        let w = root.display().to_string();
        let a = |v: &[&str]| -> Vec<String> { v.iter().map(|x| (*x).to_string()).collect() };
        let runs: [(&str, Vec<String>); 6] = [
            (
                "split",
                a(&[
                    "--workspace",
                    &w,
                    "apply",
                    "--from",
                    "quarn-ledger",
                    "--new-id",
                    "quarn-v2",
                    "--name",
                    "Quarn v2",
                    "--type",
                    "Service",
                    "--alias",
                    "qv2",
                    "--reason",
                    "two systems",
                    "--dry-run",
                ]),
            ),
            (
                "split",
                a(&[
                    "--workspace",
                    &w,
                    "apply",
                    "--from",
                    "x",
                    "--new-id",
                    "y",
                    "--name",
                    "Y",
                    "--type",
                    "Person",
                    "--alias",
                    "Yew",
                    "--reason",
                    "r",
                    "--evidence",
                    "em-20300101-01=Yew sent it",
                    "--dry-run",
                ]),
            ),
            (
                "split",
                a(&[
                    "--workspace",
                    &w,
                    "apply",
                    "--from",
                    "halden",
                    "--new-id",
                    "halden-cache",
                    "--name",
                    "Halden cache",
                    "--type",
                    "Project",
                    "--alias",
                    "hcache",
                    "--alias",
                    "halden cache",
                    "--reason",
                    "cache",
                    "--dry-run",
                ]),
            ),
            (
                "alias_guard",
                a(&[
                    "--workspace",
                    &w,
                    "remove",
                    "--entity",
                    "oriel-intake",
                    "--alias",
                    "intake",
                    "--reason",
                    "too common",
                    "--dry-run",
                ]),
            ),
            (
                "alias_guard",
                a(&[
                    "--workspace",
                    &w,
                    "remove",
                    "--entity",
                    "tessaly",
                    "--alias",
                    "offsite planner",
                    "--reason",
                    "words",
                    "--dry-run",
                ]),
            ),
            (
                "alias_guard",
                a(&[
                    "--workspace",
                    &w,
                    "remove",
                    "--entity",
                    "brennick-index",
                    "--alias",
                    "index",
                    "--reason",
                    "2031 cleanup",
                    "--dry-run",
                ]),
            ),
        ];
        for (c, args) in &runs {
            // exit 2 is also argparse's usage error: each line parses, so its 2 is the refusal (no such entity)
            let spec = if *c == "split" { SPLIT } else { ALIAS_GUARD };
            let parsed = crate::argparse::parse(&tks_core::json::parse_str(spec).unwrap(), args);
            assert!(
                matches!(parsed, crate::argparse::Parsed::Args(_)),
                "{c} {args:?} parses"
            );
            let code = if *c == "split" {
                split(args)
            } else {
                alias_guard(args)
            };
            assert_eq!(
                format!("{code:?}"),
                format!("{:?}", ExitCode::from(2)),
                "{c} {args:?}"
            );
        }
        drop(held);
    }

    /// M-5 (D8F-6): a merge that keeps no fact prints no note (every merge so far); one that keeps facts names them, the source and
    /// the target, whether it is a dry run or not.
    #[test]
    fn kept_note_only_when_facts_are_kept() {
        for out in [
            json!({"from": "halden", "into": "halden-ledger", "facts_kept": []}),
            json!({"from": "halden", "into": "halden-ledger"}),
            json!({"dry_run": true, "from": "quarn", "into": "quarn-v2", "facts_kept": []}),
        ] {
            assert_eq!(kept_note(&out), None, "{out}");
        }
        let one = json!({"dry_run": true, "from": "quarn", "into": "quarn-v2", "facts_kept": [{"fact_id": "f1", "side": "subject"}]});
        assert_eq!(
            kept_note(&one).as_deref(),
            Some(
                "note: 1 referenced duplicate fact(s) stay on quarn (f1): after the merge they name an id that resolves only as an alias of quarn-v2"
            )
        );
        let two = json!({"from": "oriel", "into": "oriel-intake", "facts_kept": [{"fact_id": "f2", "side": "subject"}, {"fact_id": "f3", "side": "object"}]});
        assert!(kept_note(&two).is_some_and(|n| n.starts_with("note: 2 ")
            && n.contains("(f2, f3)")
            && n.ends_with("oriel-intake")));
    }
}
