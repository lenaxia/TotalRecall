//! The read side of the command line: `tks <cmd>` = `python3 tools/tks_ws.py api_cli <cmd>` (`tks/api_cli.py`), every command one
//! Level-1 operation on the workspace, opened read-only (nothing is written but the query log the workspace policy asks for).
//!
//! ```text
//! tks [--workspace DIR | --db DB [--corpus DIR]] CMD ...       DIR default: $TKS_WORKSPACE, else ~/tks-ws
//!   ask SUBJECT PREDICATE [--as-of D] [--object] [--doc D] [--revision N] [--clean-only] [--weak] [--history] [--compact] [--json]
//!   query TEXT [--predicate P] [--doc D] [--limit 50] [--clean-only] [--weak] [--history] [--compact] [--json]
//!   search TEXT [--kind K]... [--since D] [--until D] [--doc D] [--owner O] [--stated-by W] [--status S]... [--predicate P]
//!          [--unconfirmed|--confirmed] [--match auto|all|any] [--limit 20] [--offset 0] [--detail] [--compact] [--weak] [--history] [--json]
//!   documents [--title W] [--from D] [--to D] [--kind K] [--source-type S] [--possible-hr|--no-possible-hr] [--with-rows] [--limit 50] [--offset 0] [--json]
//!   commitments [--text W] [--kind K]... [--status S]... [--owner O] [--stated-by W] [--for P] [--subject S] [--unresolved-owner|--resolved-owner]
//!          [--has-owner] [--due-after D] [--due-before D] [--has-due] [--overdue] [--as-of D] [--since D] [--until D] [--doc D] [--clean-only]
//!          [--weak] [--history] [--order observed|due|relevance] [--group-by doc|owner|entity] [--with-rows] [--compact] [--limit 50] [--offset 0] [--json]
//!   asks [--person P] [--as-of D] [--text W] [--include-done] [--include-stale] [--include-own] [--asks-only] [--include-involved] [--include-lapsed] [--include-waiting] [--limit 30] [--cursor C] [--json]
//!   entity TEXT [--as-of D] [--doc D] [--revision N] [--clean-only] [--lines 80] [--json]
//!   entities TEXT [--type T]... [--limit 10] [--json]
//!   timeline TEXT [--docs 10] [--per-doc 5] [--since D] [--until D] [--as-of D] [--clean-only] [--json]
//!   neighbours|neighbors TEXT [--depth 1] [--kinds K,..] [--mentions] [--clean-only] [--as-of D] [--lines 80] [--json]
//!   path A B [--max-hops 3] [--mentions] [--clean-only] [--as-of D] [--json]
//!   export-graph [--format graphml|json] [--out FILE] [--mentions] [--clean-only]
//!   history slot|slips|owners|decisions [TEXT] [--predicate P] [--as-of D] [--since D] [--until D] [--doc D] [--revision N]
//!          [--only-changed] [--clean-only] [--limit 50] [--offset 0] [--json]
//!   diff DOC_ID [--from N] [--to N] [--no-rows] [--json]
//! ```
//!
//! Without `--json` the text view of the reference; with it `json.dumps(result, indent=2)`. A view whose renderer belongs to a port
//! package that has not landed yet prints the JSON and says so on stderr.

#![allow(
    clippy::too_many_lines,
    clippy::many_single_char_names,
    clippy::items_after_statements
)] // tables of the reference's argparse

use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use tks_l1::Dispatcher;
use tks_workspace::Workspace;

const USAGE: &str = "usage: tks [--workspace DIR | --db DB [--corpus DIR]] ask|query|search|documents|commitments|asks|entity|entities|timeline|neighbours|path|export-graph|history|diff ...";

/// The commands of this module.
pub const COMMANDS: &[&str] = &[
    "ask",
    "query",
    "search",
    "documents",
    "commitments",
    "asks",
    "entity",
    "entities",
    "timeline",
    "neighbours",
    "neighbors",
    "path",
    "export-graph",
    "history",
    "diff",
];

/// The Level-2 commands `tools/tks_ws.py` hands to `tks_agent` on the workspace: `tks [--workspace DIR] add FILE` etc.
pub const LEVEL2: &[&str] = &["add", "review", "run", "next", "answer", "drain", "status"];

/// `tks_ws.py add` (and the other Level-2 commands): `tks agent --config DIR/tks-agent.toml CMD ...` when the workspace has that file,
/// else `tks agent --workspace DIR CMD ...`.
fn level2(root: &Path, cmd: &str, rest: &[String]) -> u8 {
    let cfg = root.join("tks-agent.toml");
    let mut argv: Vec<String> = if cfg.is_file() {
        vec!["--config".into(), cfg.to_string_lossy().to_string()]
    } else {
        vec!["--workspace".into(), root.to_string_lossy().to_string()]
    };
    argv.push(cmd.to_string());
    argv.extend(rest.iter().cloned());
    tks_agent::cli::main(&argv)
}

/// The parsers of `tks.api_cli` (prog, usage, help, actions), written by `rust/tools/gen_cli_spec.py`.
const SPEC: &str = include_str!(concat!(env!("OUT_DIR"), "/api_cli.json"));

fn spec_tree() -> &'static Value {
    static S: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    S.get_or_init(|| tks_core::json::parse_str(SPEC).unwrap_or(Value::Null))
}

/// The namespace argparse returned for one command line.
struct Args {
    ns: Map<String, Value>,
}

impl Args {
    /// `a.<dest>` (`None` for an absent or None value)
    fn v(&self, k: &str) -> Option<Value> {
        self.ns.get(k).filter(|v| !v.is_null()).cloned()
    }

    fn on(&self, k: &str) -> bool {
        self.ns.get(k).is_some_and(tks_core::pyval::truthy)
    }

    fn text(&self, k: &str) -> Option<&str> {
        self.ns.get(k).and_then(Value::as_str)
    }
}

fn put(m: &mut Map<String, Value>, k: &str, v: Option<Value>) {
    if let Some(v) = v.filter(|v| !v.is_null()) {
        m.insert(k.to_string(), v);
    }
}

/// `(operation, request)` of a command: the keyword arguments `api_cli.main` passes the facade, as the operation's request.
#[allow(clippy::too_many_lines)] // one arm per command, as the reference's argument table
fn request(cmd: &str, a: &Args) -> Option<(&'static str, Map<String, Value>)> {
    let mut m = Map::new();
    let clean = a.on("clean_only");
    let b = |v: bool| Some(json!(v));
    let op = match cmd {
        "query" => {
            put(&mut m, "text", a.v("text"));
            put(&mut m, "predicate", a.v("predicate"));
            put(&mut m, "include_unconfirmed", b(!clean));
            put(&mut m, "include_weak", b(a.on("weak")));
            put(&mut m, "doc", a.v("doc"));
            put(&mut m, "limit", a.v("limit"));
            put(&mut m, "compact", b(a.on("compact")));
            put(&mut m, "include_history", b(a.on("history")));
            "facts.query"
        }
        "ask" => {
            put(&mut m, "subject", a.v("subject"));
            put(&mut m, "predicate", a.v("predicate"));
            put(&mut m, "as_of", a.v("as_of"));
            put(&mut m, "via_object", b(a.on("via_object")));
            put(&mut m, "include_unconfirmed", b(!clean));
            put(&mut m, "include_weak", b(a.on("weak")));
            put(&mut m, "doc", a.v("doc"));
            put(&mut m, "compact", b(a.on("compact")));
            put(&mut m, "include_history", b(a.on("history")));
            put(&mut m, "revision", a.v("revision"));
            "facts.ask"
        }
        "documents" => {
            for (k, d) in [
                ("title", "title"),
                ("date_from", "date_from"),
                ("date_to", "date_to"),
                ("kind", "kind"),
                ("source_type", "source_type"),
                ("possible_hr", "possible_hr"),
                ("with_rows", "with_rows"),
                ("limit", "limit"),
                ("offset", "offset"),
            ] {
                put(&mut m, k, a.v(d));
            }
            "documents.list"
        }
        "search" => {
            for k in [
                "text",
                "kind",
                "since",
                "until",
                "doc",
                "owner",
                "status",
                "predicate",
                "unconfirmed",
                "match",
                "limit",
                "offset",
                "stated_by",
            ] {
                put(&mut m, k, a.v(k));
            }
            put(&mut m, "detail", b(a.on("detail")));
            put(&mut m, "include_weak", b(a.on("weak")));
            put(&mut m, "compact", b(a.on("compact")));
            put(&mut m, "include_history", b(a.on("history")));
            "facts.search"
        }
        "commitments" => {
            for k in [
                "text",
                "kind",
                "status",
                "owner",
                "subject",
                "unresolved_owner",
                "has_owner",
                "due_after",
                "due_before",
                "has_due",
                "as_of",
                "since",
                "until",
                "doc",
                "order",
                "group_by",
                "with_rows",
                "limit",
                "offset",
                "stated_by",
            ] {
                put(&mut m, k, a.v(k));
            }
            put(&mut m, "overdue", b(a.on("overdue")));
            put(&mut m, "include_unconfirmed", b(!clean));
            put(&mut m, "include_weak", b(a.on("weak")));
            put(&mut m, "compact", b(a.on("compact")));
            put(&mut m, "include_history", b(a.on("history")));
            put(&mut m, "for_person", a.v("for_"));
            "commitments.query"
        }
        "asks" => {
            for k in ["person", "as_of", "text", "limit", "cursor"] {
                put(&mut m, k, a.v(k));
            }
            put(&mut m, "include_done", b(a.on("include_done")));
            put(&mut m, "include_stale", b(a.on("include_stale")));
            if a.on("include_involved") {
                put(&mut m, "include_involved", b(true)); // AC-2
            }
            if a.on("include_lapsed") {
                put(&mut m, "include_lapsed", b(true)); // AC-6
            }
            if a.on("include_waiting") {
                put(&mut m, "include_waiting", b(true)); // AW-1
            }
            // RAS-3: own action items are in the default view; `--asks-only` leaves them out (`--include-own` is kept and is the default)
            if a.on("asks_only") {
                put(&mut m, "include_own", b(false));
            } else if a.on("include_own") {
                put(&mut m, "include_own", b(true));
            }
            "commitments.asks"
        }
        "entity" => {
            put(&mut m, "surface", a.v("text"));
            put(&mut m, "as_of", a.v("as_of"));
            put(&mut m, "include_unconfirmed", b(!clean));
            put(&mut m, "doc", a.v("doc"));
            put(&mut m, "revision", a.v("revision"));
            "entities.get"
        }
        "entities" => {
            put(&mut m, "text", a.v("text"));
            put(&mut m, "types", a.v("type"));
            put(&mut m, "limit", a.v("limit"));
            "entities.search"
        }
        "timeline" => {
            for k in ["text", "docs", "per_doc", "since", "until", "as_of"] {
                put(&mut m, k, a.v(k));
            }
            put(&mut m, "include_unconfirmed", b(!clean));
            "facts.timeline"
        }
        "neighbours" | "neighbors" => {
            put(&mut m, "entity", a.v("text"));
            put(&mut m, "depth", a.v("depth"));
            put(
                &mut m,
                "kinds",
                a.text("kinds")
                    .filter(|k| !k.is_empty())
                    .map(|k| json!(k.split(',').collect::<Vec<_>>())),
            );
            put(&mut m, "include_staged", b(!clean));
            put(&mut m, "mentions", b(a.on("mentions")));
            put(&mut m, "as_of", a.v("as_of"));
            "graph.neighbourhood"
        }
        "path" => {
            put(&mut m, "source", a.v("a"));
            put(&mut m, "target", a.v("b"));
            put(&mut m, "max_hops", a.v("max_hops"));
            put(&mut m, "include_staged", b(!clean));
            put(&mut m, "mentions", b(a.on("mentions")));
            put(&mut m, "as_of", a.v("as_of"));
            "graph.path"
        }
        "export-graph" => {
            put(&mut m, "format", a.v("format"));
            put(&mut m, "include_staged", b(!clean));
            put(&mut m, "mentions", b(a.on("mentions")));
            "graph.export"
        }
        "history" => {
            put(&mut m, "view", a.v("view"));
            put(&mut m, "text", a.v("text"));
            put(&mut m, "as_of", a.v("as_of"));
            put(&mut m, "limit", a.v("limit"));
            put(&mut m, "offset", a.v("offset"));
            match a.text("view").unwrap_or_default() {
                "slot" => {
                    put(&mut m, "predicate", a.v("predicate"));
                    put(&mut m, "doc", a.v("doc"));
                    put(&mut m, "revision", a.v("revision"));
                    put(&mut m, "include_unconfirmed", b(!clean));
                }
                "slips" | "owners" => {
                    put(&mut m, "since", a.v("since"));
                    put(&mut m, "until", a.v("until"));
                }
                _ => {
                    put(&mut m, "only_changed", b(a.on("only_changed")));
                    put(&mut m, "since", a.v("since"));
                    put(&mut m, "until", a.v("until"));
                }
            }
            "facts.history"
        }
        "diff" => {
            put(&mut m, "doc_id", a.v("doc_id"));
            put(&mut m, "from_rev", a.v("from_rev"));
            put(&mut m, "to_rev", a.v("to_rev"));
            put(&mut m, "include_rows", b(!a.on("no_rows")));
            "documents.diff"
        }
        _ => return None,
    };
    Some((op, m))
}

/// The workspace directory: `--workspace DIR`, else `$TKS_WORKSPACE`, else `~/tks-ws` (`tools/tks_ws.py`).
fn workspace_root(given: Option<&str>) -> PathBuf {
    let raw = given
        .map(str::to_string)
        .or_else(|| std::env::var("TKS_WORKSPACE").ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| "~/tks-ws".into());
    match raw.strip_prefix("~/") {
        Some(rest) => PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(rest),
        None => PathBuf::from(raw),
    }
}

fn open(
    root: Option<&str>,
    db: Option<&str>,
    corpus: Option<&str>,
) -> Result<(Dispatcher, Option<Workspace>), String> {
    let ws = if let (Some(db), None) = (db, root) {
        let corpus = corpus.map_or_else(
            || PathBuf::from(std::env::var("TKS_CORPUS").unwrap_or_else(|_| "corpus".into())),
            PathBuf::from,
        );
        let mut w = Workspace::at(db, corpus, None, None);
        w.read_only = true;
        w
    } else {
        let root = workspace_root(root);
        let mut w = Workspace::open(&root, true, None).map_err(|e| format!("error: {e}"))?;
        if let Some(db) = db {
            w.db_path = PathBuf::from(db);
        }
        w
    };
    let keep = ws.clone();
    let kb = tks_engine::facade::Tks::open(ws, true).map_err(|e| e.message)?;
    Ok((
        Dispatcher::new(kb, tks_tasks::PassConfig::default(), false),
        Some(keep),
    ))
}

/// `tks.backlog.log_query`: one line per read query when the policy keeps a query log (`poc.backlog.query_log`). Never fails.
fn log_query(ws: &Workspace, root: Option<&Path>, text: &str, cmd: &str) {
    let Some(root) = root else { return };
    let on = std::fs::read_to_string(root.join("workspace.json"))
        .ok()
        .and_then(|t| tks_core::json::parse_str(&t).ok())
        // D31: through the one policy reader (a boolean; a policy it refuses keeps no log)
        .and_then(|v: Value| tks_workspace::WorkspacePolicies::from_value(v.get("policies")).ok())
        .is_some_and(|p| p.backlog.query_log);
    if !on || text.trim().is_empty() {
        return;
    }
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let path = ws.corpus_out().join("query_log.jsonl");
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
    if let Ok(mut fh) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&path)
    {
        let t: String = text.trim().chars().take(200).collect();
        let line = tks_core::pyjson::dumps(
            &json!({"at": tks_workspace::iso(tks_workspace::Clock::now_epoch(&tks_workspace::SystemClock)), "cmd": cmd, "text": t}),
        );
        let _ = writeln!(fh, "{line}");
    }
}

/// `tks.readcache.server_call`: the result of `op` from the server that serves this workspace (its `out/.tks-server.json`), or `None`
/// when there is none, it is not running, it needs a token this process does not have, or anything fails. `TKS_SERVER=0` disables it.
fn server_call(root: &Path, op: &str, req: &Map<String, Value>) -> Option<Value> {
    use tks_sdk::Api as _;
    if std::env::var("TKS_SERVER").is_ok_and(|v| v == "0") {
        return None;
    }
    let ws = Workspace::open(root, true, None).ok()?;
    let d: Value =
        tks_core::json::parse_str(&std::fs::read_to_string(ws.out_dir.join(".tks-server.json")).ok()?)
            .ok()?;
    let pid = d.get("pid")?.as_u64()?;
    if !Path::new(&format!("/proc/{pid}")).exists() {
        return None;
    }
    let url = d.get("url")?.as_str()?;
    if !["http://127.0.0.1:", "http://[::1]:", "http://localhost:"]
        .iter()
        .any(|p| url.starts_with(p))
    {
        return None;
    }
    let mut client = tks_sdk::Client::new(url)
        .ok()?
        .with_timeout(std::time::Duration::from_secs(10));
    if d.get("auth").and_then(Value::as_str) == Some("bearer") {
        let tok = match d.get("token_file").and_then(Value::as_str) {
            Some(f) => std::fs::read_to_string(f).ok()?.trim().to_string(),
            None => std::env::var(d.get("token_env").and_then(Value::as_str).unwrap_or_default())
                .unwrap_or_default(),
        };
        if tok.is_empty() {
            return None;
        }
        client = client.with_token(tok);
    }
    client
        .call(op, &Value::Object(req.clone()))
        .ok()
        .filter(Value::is_object)
}

/// The text view of a result (the reference's renderer for the command), or `None` when that renderer has not been ported yet.
fn text_view(cmd: &str, res: &Value, lines: usize) -> Option<String> {
    match cmd {
        "entity" if res.get("page").and_then(Value::as_str) == Some("revision") => {
            Some(tks_history::format_revision_page(res))
        }
        "entity" => Some(tks_history::text::format_entity(res, lines)),
        "entities" => Some(tks_history::text::format_entity_search(res)),
        "timeline" => Some(tks_history::text::format_timeline(res)),
        "neighbours" | "neighbors" => Some(tks_history::format_neighbourhood(res, lines)),
        "path" => Some(tks_history::format_path(res)),
        "query" => Some(tks_engine::render::format_result(res)),
        "ask" => Some(tks_engine::render::format_ask(res)),
        "documents" => Some(tks_engine::render::format_documents(res)),
        "search" => Some(tks_engine::render::format_search(res)),
        "commitments" => Some(tks_engine::render::format_commitments(res)),
        "history" => Some(tks_history::format_history(res)),
        "asks" => Some(tks_asks::format_asks(res)),
        "diff" => Some(tks_mcp::render("documents.diff", res, &crate::render_hooks())),
        _ => None,
    }
}

fn print(text: &str) {
    use std::io::Write as _;
    let _ = writeln!(std::io::stdout().lock(), "{text}");
}

/// `tks [--workspace DIR | --db DB [--corpus DIR]] CMD ...`. Exit status as `api_cli`: 0, 1 for a refused request, 2 for bad usage.
pub fn run(args: &[String]) -> u8 {
    match go(args) {
        Ok(code) => code,
        Err(m) => {
            eprintln!("{m}");
            2
        }
    }
}

/// CX-7: the `query` arguments of an `ask` given one positional only (`None` otherwise, or for `-h`): the text and the options
/// `query` also has (`--doc`, `--clean-only`, `--weak`, `--history`, `--json`, `--compact`); `--as-of`, `--revision` and `--object`
/// have no `query` form and are dropped.
fn ask_as_query(tail: &[String]) -> Option<Vec<String>> {
    let (mut pos, mut keep) = (Vec::new(), Vec::new());
    let mut i = 0;
    while i < tail.len() {
        let a = tail[i].as_str();
        match a {
            "-h" | "--help" | "--" => return None,
            "--as-of" | "--revision" => i += 1,
            "--doc" | "--workspace" | "--db" | "--corpus" => {
                keep.extend(tail.get(i..i + 2).unwrap_or_default().iter().cloned());
                i += 1;
            }
            "--clean-only" | "--weak" | "--history" | "--json" | "--compact" => keep.push(a.to_string()),
            _ if a.starts_with("--") => {}
            _ => pos.push(a.to_string()),
        }
        i += 1;
    }
    let [text] = pos.as_slice() else { return None };
    let mut q = vec![text.clone()];
    q.extend(keep);
    Some(q)
}

fn go(args: &[String]) -> Result<u8, String> {
    // the Rust-only launcher flags before the command: `--workspace DIR` (tools/tks_ws.py), `--corpus DIR` (with `--db`, the M7 form)
    let (mut root, mut corpus) = (None, None);
    let mut pre: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--workspace" => root = args.get(i + 1).cloned(),
            "--corpus" => corpus = args.get(i + 1).cloned(),
            "--db" => pre.extend(args.get(i..i + 2).unwrap_or_default().iter().cloned()),
            _ => break,
        }
        i += 2;
    }
    let rest = &args[i.min(args.len())..];
    let Some((cmd, tail)) = rest.split_first() else {
        return Err(USAGE.into());
    };
    // `check | statedump | seed [--workspace DIR]`: the workspace may also follow the command
    let mut tail: Vec<String> = tail.to_vec();
    if ["check", "statedump", "seed"].contains(&cmd.as_str())
        && let Some(k) = tail.iter().position(|a| a == "--workspace")
        && k + 1 < tail.len()
    {
        root = Some(tail[k + 1].clone());
        tail.drain(k..k + 2);
    }
    // CX-7: `ask` with ONE positional (free text, not SUBJECT PREDICATE) is answered as `query TEXT`, with a hint on stderr
    let mut cmd = cmd.clone();
    if cmd == "ask"
        && let Some(q) = ask_as_query(&tail)
    {
        eprintln!(
            "tks ask needs SUBJECT PREDICATE (for example: tks ask Kestrel owns); showing tks query instead (or try tks search)"
        );
        cmd = "query".into();
        tail = q;
    }
    let cmd = &cmd;
    let tail = tail.as_slice();
    if LEVEL2.contains(&cmd.as_str()) {
        return Ok(level2(&workspace_root(root.as_deref()), cmd, tail));
    }
    if cmd == "check" {
        // `tks_ws.py check` is package e's `tks check` (tks-backup)
        let root = workspace_root(root.as_deref()).to_string_lossy().to_string();
        return Ok(tks_backup::check_main(&["--workspace".to_string(), root]));
    }
    if cmd == "statedump" && root.is_some() {
        // `tks_ws.py statedump [--md5]`: the canonical logical state of the workspace's database (read-only)
        let ws = Workspace::open(&workspace_root(root.as_deref()), true, None)
            .map_err(|e| format!("error: {e}"))?;
        let st = tks_store::SqliteStore::open(&ws.db_path, tks_store::OpenMode::ReadOnly, "")
            .map_err(|e| format!("error: {e}"))?;
        // `canonical_json(logical_state(st))`: the dump without the trailing newline `dump_text` ends with
        let text = tks_store::statedump::dump_text(&st)
            .map_err(|e| e.to_string())?
            .trim_end_matches('\n')
            .to_string();
        print(&if tail.first().map(String::as_str) == Some("--md5") {
            crate::md5::hex(text.as_bytes())
        } else {
            text
        });
        return Ok(0);
    }
    if cmd == "seed" && root.is_some() {
        // `tks_ws.py seed`: opening the store writable replays the registry log and runs the migrations
        let opts = tks_sdk::OpenOptions::default();
        drop(tks_sdk::Tks::open(workspace_root(root.as_deref()), &opts).map_err(|e| format!("error: {e}"))?);
        print("seeded");
        return Ok(0);
    }
    // `tks api_cli ARGS` is `python3 -m tks.api_cli ARGS` (tools/tks_ws.py api_cli); `tks CMD ARGS` the same with CMD first, where the M7
    // form may also put `--workspace` / `--db` / `--corpus` after the command
    let mut parsed_argv: Vec<String> = pre;
    if cmd == "api_cli" {
        parsed_argv.extend(tail.iter().cloned());
    } else {
        let mut j = 0;
        let mut after: Vec<String> = vec![cmd.clone()];
        while j < tail.len() {
            match tail[j].as_str() {
                "--workspace" | "--db" | "--corpus" if j + 1 < tail.len() => {
                    let v = tail[j + 1].clone();
                    match tail[j].as_str() {
                        "--workspace" => root = Some(v),
                        "--db" => parsed_argv.extend(["--db".to_string(), v]),
                        _ => corpus = Some(v),
                    }
                    j += 2;
                }
                _ => {
                    after.push(tail[j].clone());
                    j += 1;
                }
            }
        }
        parsed_argv.extend(after);
    }
    let a = match crate::argparse::parse(spec_tree(), &parsed_argv) {
        crate::argparse::Parsed::Exit { code, stdout, stderr } => {
            use std::io::Write as _;
            let _ = std::io::stdout().lock().write_all(stdout.as_bytes());
            let _ = std::io::stderr().lock().write_all(stderr.as_bytes());
            return Ok(code);
        }
        crate::argparse::Parsed::Args(ns) => Args { ns },
    };
    let cmd = a.text("cmd").unwrap_or_default().to_string();
    let db = a.text("db").map(str::to_string);
    let (mut d, ws) = open(root.as_deref(), db.as_deref(), corpus.as_deref())?;
    if cmd == "reindex" {
        let prov = tks_engine::read::provenance_of(&d.tks.store).map_err(|e| e.to_string())?;
        let rt = tks_engine::read::Retriever::new(&d.tks.store, Some(&d.tks.ws.corpus_dir), &prov)
            .map_err(|e| e.to_string())?;
        print(&tks_core::pyjson::dumps_indent(
            &tks_engine::read::reindex(&rt).map_err(|e| e.to_string())?,
            2,
        ));
        return Ok(0);
    }
    let (op, req) = request(&cmd, &a).ok_or_else(|| USAGE.to_string())?;
    let asked = if cmd == "ask" {
        a.text("subject")
    } else {
        a.text("text")
            .filter(|_| ["search", "query", "entity", "timeline"].contains(&cmd.as_str()))
    };
    if let (Some(ws), Some(t)) = (&ws, asked) {
        log_query(
            ws,
            Some(&ws.root.clone().unwrap_or_else(|| workspace_root(root.as_deref()))),
            t,
            &cmd,
        );
    }
    if db.is_none() && (cmd == "search" || cmd == "commitments") {
        // a running server of this workspace answers (`tks.readcache.server_call`; the same arguments, the same result)
        if let Some(res) = server_call(&workspace_root(root.as_deref()), op, &req) {
            print(&if a.on("json") {
                tks_core::pyjson::dumps_indent(&res, 2)
            } else {
                text_view(&cmd, &res, 80).unwrap_or_default()
            });
            return Ok(0);
        }
    }
    let explicit_limit = args.iter().any(|x| x == "--limit" || x.starts_with("--limit="));
    let res = if cmd == "asks" && explicit_limit {
        match asks_pages(&mut d, op, &req) {
            Ok(r) => r,
            Err(e) => return Ok(refused(&cmd, &e)),
        }
    } else {
        match d.call(op, &Value::Object(req)) {
            Ok(r) => r,
            Err(e) => return Ok(refused(&cmd, &e)),
        }
    };
    if cmd == "export-graph" {
        return export_graph(&mut d, &a, &res);
    }
    let lines = a
        .v("lines")
        .and_then(|v| v.as_u64())
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(80);
    if a.on("json") {
        print(&tks_core::pyjson::dumps_indent(&res, 2));
    } else if let Some(t) = text_view(&cmd, &res, lines) {
        print(&t);
    } else {
        eprintln!("tks {cmd}: the text view is not ported yet; printing the JSON result");
        print(&tks_core::pyjson::dumps_indent(&res, 2));
    }
    Ok(0)
}

/// AC-4: `asks --limit N` lists N asks: the operation pages by bytes (`max_bytes`) as well as by count, so the pages are read until N
/// rows or the end; the answer is the operation's first page with every row read, cut to N, and the cursor of the row after the last.
fn asks_pages(d: &mut Dispatcher, op: &str, req: &Map<String, Value>) -> Result<Value, tks_l1::OpError> {
    let want = req
        .get("limit")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(30)
        .clamp(1, 200);
    let mut first = d.call(op, &Value::Object(req.clone()))?;
    let start = first.get("offset").and_then(Value::as_u64).unwrap_or(0);
    let mut rows: Vec<Value> = first["asks"].as_array().cloned().unwrap_or_default();
    let mut next = first.get("next_cursor").cloned().unwrap_or(Value::Null);
    while rows.len() < want && next.is_string() {
        let mut r = req.clone();
        r.insert("cursor".into(), next.clone());
        let page = d.call(op, &Value::Object(r))?;
        let got = page["asks"].as_array().cloned().unwrap_or_default();
        if got.is_empty() {
            break;
        }
        rows.extend(got);
        next = page.get("next_cursor").cloned().unwrap_or(Value::Null);
    }
    if rows.len() > want {
        rows.truncate(want);
        next = json!(format!("o{}", start + want as u64));
    }
    if let Some(o) = first.as_object_mut() {
        o.insert("truncated".into(), json!(next.is_string()));
        o.insert("next_cursor".into(), next);
        o.insert("asks".into(), Value::Array(rows));
    }
    Ok(first)
}

/// A refused request, as `api_cli` reports it: the commands that catch `TksError` print `CODE: CODE: message` and the candidates and
/// exit 1; for the others the reference lets the exception end the process (exit 1, a traceback whose last line names it).
fn refused(cmd: &str, e: &tks_l1::OpError) -> u8 {
    let code = e.code.as_str();
    let catches = [
        "entity",
        "neighbours",
        "neighbors",
        "path",
        "export-graph",
        "history",
        "diff",
    ]
    .contains(&cmd);
    if !catches {
        eprintln!(
            "{}",
            tks_core::cli::error_line(&format!("TksError: {code}: {}", e.message))
        );
        return 1;
    }
    eprintln!("{code}: {code}: {}", e.message);
    for c in e
        .details
        .get("candidates")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let st = |k: &str| {
            c.get(k)
                .filter(|v| tks_core::pyval::truthy(v))
                .map(tks_core::pyval::py_str)
        };
        if cmd == "history" || cmd == "diff" {
            let who = c
                .get("title")
                .filter(|v| tks_core::pyval::truthy(v))
                .or_else(|| c.get("name"))
                .map_or_else(|| "None".into(), tks_core::pyval::py_repr);
            eprintln!(
                "  candidate {} {who}",
                st("doc_id")
                    .or_else(|| st("entity_id"))
                    .unwrap_or_else(|| "None".into())
            );
        } else {
            eprintln!(
                "  candidate {} {} ({})",
                c.get("entity_id")
                    .map_or_else(|| "None".into(), tks_core::pyval::py_str),
                c.get("name")
                    .map_or_else(|| "None".into(), tks_core::pyval::py_repr),
                c.get("how")
                    .map_or_else(|| "None".into(), tks_core::pyval::py_str)
            );
        }
    }
    1
}

fn export_graph(d: &mut Dispatcher, a: &Args, res: &Value) -> Result<u8, String> {
    let json_fmt = a.text("format") == Some("json");
    let body = if json_fmt {
        let mut m = res.as_object().cloned().unwrap_or_default();
        m.shift_remove("format");
        tks_core::pyjson::Dumps::default()
            .indent(1)
            .ascii(false)
            .dumps(&Value::Object(m))
    } else {
        res.get("graphml")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let Some(out) = a.text("out") else {
        print(&body);
        return Ok(0);
    };
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let mut fh = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(out)
        .map_err(|e| format!("{out}: {e}"))?;
    fh.write_all(body.as_bytes()).map_err(|e| format!("{out}: {e}"))?;
    let counts = if json_fmt {
        res.get("counts").cloned().unwrap_or(Value::Null)
    } else {
        let r = d
            .call("graph.export", &json!({"format": "json", "include_staged": !a.on("clean_only"), "mentions": a.on("mentions")}))
            .map_err(|e| e.message)?;
        r.get("counts").cloned().unwrap_or(Value::Null)
    };
    let c = |k: &str| {
        counts
            .get(k)
            .map_or_else(|| "None".into(), tks_core::pyval::py_str)
    };
    print(&format!(
        "wrote {out}: {} nodes, {} edges ({} confirmed, {} unconfirmed, {} co-mentions), {} possible_hr quote(s) left out",
        c("nodes"),
        c("edges"),
        c("confirmed"),
        c("staged"),
        c("co_mentions"),
        c("quotes_withheld")
    ));
    Ok(0)
}
