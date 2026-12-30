//! `tks [--workspace DIR] clarify ...` = `tks clarify ...` / `tools/tks_ws.py clarify ...` (`tks/cli/clarify.py`, package c): the
//! clarification queue, the fast review, auto-promotion, the backlog rules and their rerun.
//!
//! The dispatch is the reference's: the global `--db PATH` is taken out of argv first (`--sources` and `--sources-workdir` too, and ignored: SP-4); the
//! commands of `NEW_COMMANDS` (and `export` / `apply` without a legacy file argument) parse their arguments with the reference's
//! per-command parsers (`data/clarify.json`, `rust/tools/gen_cli_spec.py`), so usage, help and error texts are byte-identical; `list`,
//! `resolve`, `requeue`, `retype` and the legacy `export answers.json` / `apply answers.json` read argv by position; anything else
//! prints the module docstring. A `sys.exit(message)` of the reference prints the message and exits 1; an uncaught exception prints
//! the last line of its traceback and exits 1.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use tks_core::CollectBTree;
use tks_core::SortDyn;

use serde_json::{Map, Value, json};
use tks_autopromote::model::RunOpts;
use tks_core::pyval::{py_repr, py_repr_str, truthy};
use tks_store::{Row, SqliteStore, Store, row_str};
use tks_triage::bulk::{ApplyOpts, PageOpts};
use tks_triage::{AnalyzeOpts, State};
use tks_workspace::Workspace;

const SPEC: &str = include_str!(concat!(env!("OUT_DIR"), "/clarify.json"));

/// The module docstring of `tks/cli/clarify.py` (`print(__doc__)`).
const DOC: &str = r#"The clarification queue — where the user answers what the system cannot.

  tks clarify list                     # open items
  tks clarify export answers.json      # dump open items to a file for the user
  tks clarify apply answers.json       # user's answers -> registry actions
  tks clarify resolve "Surface" alias sync-engine
  tks clarify resolve "Surface" new Project project-hydra
  tks clarify resolve "Surface" noise
  tks clarify requeue                  # docs to re-extract after resolutions
  tks clarify retype <entity_id> <Type>  # fix an entity's type (audit row + registry log);
                                       # then run: tks --workspace <ws> extract promote
  tks clarify list --all               # also show `generic` surfaces ("the team", "he", dates...)

Fast review (tks.triage; concept groups ranked by impact; answers apply to the whole group, then
promote + re-bind commitments run automatically; every decision is audited and undoable):
  tks clarify queue [--n 20] [--offset N] [--min-docs K] [--kind person|service|project|team|any] [--all]
  tks clarify review [--n 30] [--resume]        # one key per group (stdin works for scripts)
  tks clarify export [--n 100] > review.md      # edit `answer:` lines, then:
  tks clarify apply review.md [--dry-run]       # (apply answers.json keeps the legacy JSON form)
  tks clarify undo --last N                     # revert the last N decisions
  tks clarify stats [--by-kind]                 # payoff of answering the first 20/50/100 groups (split by kind)
  tks clarify queue --kind person               # people first: glossary people matching first name/alias/handle
Automatic promotion from definitions in documents (flagged, reversible; tks.autopromote):
  tks clarify auto [--dry-run] [--doc ID] [--min-confidence X] [--full]
  tks clarify auto-review [--n 20]  |  auto-log
  tks clarify backlog [--dry-run [--explain]] [--doc ID]   # the backlog rules (tks.backlog; `auto` runs them too)
  tks clarify rerun [--dry-run [--explain]]    # decide past backlog decisions again under the current rules (tks.backlog_rerun)
  tks clarify rerun-undo EVENT_ID              # undo one rerun (its event id is printed by `rerun`)
Global: --db PATH (default out/$TKS_DB).

Answer forms:  alias:<entity_id>   new:<EntityType>:<entity_id>   noise
Every resolution writes the registry (alias / entity / ignore-list) and names the
docs to re-extract — improving the glossary is a re-run, never an edit.

Open-world usage: unresolved surfaces from staged facts (tks --workspace <ws> extract staged) are
queued here. `list` shows, per surface: the deterministic SUGGESTION (best candidate entity,
score, band likely_variant|possible_variant|new_concept, reasons), the type guess, how many
documents mention it and a sample quote. Suggestions never bind anything; only an answer
does. After answering run `tks --workspace <ws> extract promote` to move the staged facts whose
endpoints now resolve into `facts` (no re-extraction needed for staged facts).
"#;

/// SP-4: what `clarify enrich` / `clarify stale` answer since the lookup sources were removed.
pub const REMOVED_SOURCES: &str =
    "the lookup sources were removed (DECISIONS SP-2); this command no longer exists";

const NEW_COMMANDS: [&str; 10] = [
    "queue",
    "review",
    "undo",
    "stats",
    "auto",
    "auto-review",
    "auto-log",
    "backlog",
    "rerun",
    "rerun-undo",
];

/// How a command ended other than normally.
enum Stop {
    /// `sys.exit(message)`: the message on stderr, exit 1.
    Exit(String),
    /// `sys.exit(1)`.
    Code(u8),
    /// An uncaught exception: the last line of its traceback, exit 1.
    Uncaught(String),
}

impl From<tks_core::Error> for Stop {
    fn from(e: tks_core::Error) -> Self {
        Self::Uncaught(format!("TksError: {}: {}", e.code.as_str(), e.message))
    }
}

impl From<tks_triage::TriageError> for Stop {
    fn from(e: tks_triage::TriageError) -> Self {
        match e {
            tks_triage::TriageError::Store(e) => e.into(),
            tks_triage::TriageError::Decision(d) => Self::Uncaught(format!("DecisionError: {}", d.message)),
        }
    }
}

fn io(e: &std::io::Error) -> Stop {
    Stop::Uncaught(format!("OSError: {e}"))
}

type R<T> = Result<T, Stop>;

fn say(out: &mut dyn Write, s: &str) -> R<()> {
    writeln!(out, "{s}").map_err(|e| io(&e))
}

/// `tks [--workspace DIR] clarify ARGS`: `root` is the workspace directory of `tools/tks_ws.py`; without one the workspace is the
/// environment's (`W.default()`: the current directory, `TKS_CORPUS`, `TKS_DB`, ...).
pub fn run(root: Option<&Path>, args: &[String]) -> ExitCode {
    let ws = if let Some(r) = root {
        Workspace::open(r, false, None)
    } else {
        let env: BTreeMap<String, String> = std::env::vars().collect_btree();
        std::env::current_dir()
            .map_err(|e| tks_core::Error::new(tks_core::ErrorCode::Internal, e.to_string()))
            .and_then(|cwd| Workspace::from_env(&cwd, &env))
    };
    let ws = match ws {
        Ok(w) => w,
        Err(e) => {
            // `tools/tks_ws.py`: `Workspace.open` of a directory without a manifest
            eprintln!("error: {}", e.message);
            return ExitCode::from(2);
        }
    };
    let mut stdout = std::io::stdout().lock();
    match main(ws, args.to_vec(), &mut stdout) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Stop::Code(c)) => ExitCode::from(c),
        Err(Stop::Exit(m)) => {
            let _ = stdout.flush();
            eprintln!("{m}");
            ExitCode::from(1)
        }
        Err(Stop::Uncaught(line)) => {
            let _ = stdout.flush();
            eprintln!("{}", tks_core::cli::error_line(&line));
            ExitCode::from(1)
        }
    }
}

/// Take the first `flag VALUE` out of argv (the reference's `argv.index(flag)` / `del argv[i:i + 2]`).
fn take_global(argv: &mut Vec<String>, flag: &str) -> R<Option<String>> {
    let Some(i) = argv.iter().position(|a| a == flag) else {
        return Ok(None);
    };
    let v = argv
        .get(i + 1)
        .cloned()
        .ok_or_else(|| Stop::Uncaught("IndexError: list index out of range".into()))?;
    argv.drain(i..i + 2);
    Ok(Some(v))
}

fn main(mut ws: Workspace, mut argv: Vec<String>, out: &mut dyn Write) -> R<()> {
    if let Some(db) = take_global(&mut argv, "--db")? {
        ws.db_path = PathBuf::from(db);
    }
    // SP-4: the lookup sources are gone; `--sources` and `--sources-workdir` are still taken out of argv and ignored, so a script
    // that passes them keeps working
    let _ = take_global(&mut argv, "--sources")?;
    let _ = take_global(&mut argv, "--sources-workdir")?;
    let cmd = argv.first().cloned().unwrap_or_else(|| "list".into());
    if matches!(cmd.as_str(), "enrich" | "stale") {
        // SP-4: the commands of the lookup sources fail plainly instead of printing the usage with exit 0
        return Err(Stop::Exit(format!("clarify {cmd}: {REMOVED_SOURCES}")));
    }
    let legacy_file = argv.get(1).is_some_and(|a| !a.starts_with('-'));
    if NEW_COMMANDS.contains(&cmd.as_str())
        || (cmd == "export" && !legacy_file)
        // the reference's `argv[1].endswith(".json")`: case-sensitive
        || (cmd == "apply" && !(legacy_file && argv[1].as_bytes().ends_with(b".json")))
    {
        return new_main(&cmd, &argv[1..], &ws, out);
    }
    let pos = |i: usize| -> R<&String> {
        argv.get(i)
            .ok_or_else(|| Stop::Uncaught("IndexError: list index out of range".into()))
    };
    let show_all = argv.iter().any(|a| a == "--all");
    match cmd.as_str() {
        "list" => {
            let store = open(&ws, false)?;
            list(&store, show_all, out)
        }
        "export" => {
            let path = pos(1)?.clone();
            let store = open(&ws, false)?;
            let mut m = Map::new();
            for c in store.pending_clarifications()? {
                let s = row_str(&c, "surface").unwrap_or_default();
                if show_all || !tks_candidates::is_generic(s) {
                    m.insert(s.to_string(), json!(""));
                }
            }
            std::fs::write(&path, py_json_indent(&Value::Object(m))).map_err(|e| file_err(&path, &e))?;
            say(
                out,
                &format!(
                    "wrote {path} — fill values with alias:<id> | new:<Type>:<id> | noise, then: tks clarify apply {path}"
                ),
            )
        }
        "apply" => {
            let path = pos(1)?.clone();
            let store = open(&ws, false)?;
            let text = std::fs::read_to_string(&path).map_err(|e| file_err(&path, &e))?;
            let answers: Value = tks_core::json::parse_str(&text)
                .map_err(|e| Stop::Uncaught(format!("json.decoder.JSONDecodeError: {e}")))?;
            for (surface, answer) in answers.as_object().into_iter().flatten() {
                if truthy(answer) {
                    do_resolve(&store, &ws, surface, answer, out)?;
                }
            }
            print_requeue(&store, out)
        }
        "resolve" => {
            let (surface, answer) = (pos(1)?.clone(), pos(2)?.clone());
            let store = open(&ws, false)?;
            do_resolve(&store, &ws, &surface, &json!(answer), out)?;
            print_requeue(&store, out)
        }
        "requeue" => {
            let store = open(&ws, false)?;
            print_requeue(&store, out)
        }
        "retype" => {
            let store = open(&ws, false)?;
            if argv.len() < 3 {
                return Err(Stop::Exit("usage: tks clarify retype <entity_id> <Type>".into()));
            }
            let (old, new) = retype(&store, &ws, &argv[1], &argv[2])?;
            say(out, &format!("retyped {}: {old} -> {new}", py_repr_str(&argv[1])))?;
            say(
                out,
                "run  tks --workspace <ws> extract promote  to move the staged facts that now validate",
            )
        }
        _ => {
            let _ = open(&ws, false)?;
            say(out, DOC)
        }
    }
}

/// The reference's exception for a failed file read or write: `FileNotFoundError` for a missing file or directory, `OSError` otherwise.
fn file_err(path: &str, e: &std::io::Error) -> Stop {
    if e.kind() == std::io::ErrorKind::NotFound {
        Stop::Uncaught(format!(
            "FileNotFoundError: [Errno 2] No such file or directory: {}",
            py_repr_str(path)
        ))
    } else {
        io(e)
    }
}

/// `_store(readonly, ws)` = `seed.connect(ws, readonly)`: the facade's connection without the registry replay.
fn open(ws: &Workspace, readonly: bool) -> R<SqliteStore> {
    if readonly || ws.read_only {
        return Ok(ws.open_store_raw(true)?);
    }
    if let Some(d) = ws.db_path.parent() {
        std::fs::create_dir_all(d).map_err(|e| io(&e))?;
    }
    if ws.root.is_some() {
        ws.ensure_dirs()?;
    }
    Ok(ws.open_store_raw(false)?)
}

/// `json.dumps(v, indent=2)`: two-space indent, `ensure_ascii` (every non-ASCII character as `\uXXXX`, astral ones as surrogate pairs).
fn py_json_indent(v: &Value) -> String {
    use std::fmt::Write as _;
    let text = serde_json::to_string_pretty(v).unwrap_or_default();
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut units = [0u16; 2];
            for u in c.encode_utf16(&mut units) {
                let _ = write!(out, "\\u{u:04x}");
            }
        }
    }
    out
}

fn num2(v: &Value) -> String {
    v.as_f64()
        .and_then(|x| tks_core::numeric::fmt(x, 2).ok())
        .unwrap_or_else(|| tks_core::pyval::py_str(v))
}

fn s<'a>(r: &'a Row, k: &str) -> &'a str {
    row_str(r, k).unwrap_or_default()
}

/// `c.get(k) or default` for a count column.
fn count_or(r: &Row, k: &str, default: i64) -> i64 {
    r.get(k)
        .and_then(Value::as_i64)
        .filter(|n| *n != 0)
        .unwrap_or(default)
}

/// `_fmt(c, quote)`: one pending clarification of `list`.
fn fmt_item(c: &Row, quote: Option<&str>) -> String {
    let conf = c.get("confidence").filter(|v| truthy(v));
    let tag = conf.map_or_else(String::new, |v| {
        format!(" fuzzy@{} -> {}", num2(v), s(c, "entity_id"))
    });
    let guess = match row_str(c, "type_guess") {
        Some(g) if !g.is_empty() && g != "unknown" => format!(" [{g}]"),
        _ => String::new(),
    };
    let n = count_or(c, "doc_count", 1);
    let mut lines = vec![format!(
        "  {}{guess}  {n} doc(s), first seen: {}{tag}",
        py_repr_str(s(c, "surface")),
        s(c, "first_doc")
    )];
    if let Some(sid) = row_str(c, "suggested_entity_id").filter(|x| !x.is_empty()) {
        let reasons: Vec<String> = row_str(c, "suggestion_reasons")
            .filter(|x| !x.is_empty())
            .and_then(|t| serde_json::from_str::<Vec<String>>(t).ok())
            .unwrap_or_default();
        lines.push(format!(
            "      suggestion: {sid}  ({}, {})  because: {}",
            num2(c.get("suggestion_score").unwrap_or(&Value::Null)),
            s(c, "suggestion_band"),
            reasons.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
        ));
    } else if let Some(band) = row_str(c, "suggestion_band").filter(|x| !x.is_empty()) {
        lines.push(format!("      suggestion: none ({band})"));
    }
    if let Some(q) = quote {
        lines.push(format!(
            "      quote: \"{}\"",
            q.chars().take(140).collect::<String>()
        ));
    }
    lines.join("\n")
}

/// `sample_quote(store, surface)`.
fn sample_quote(store: &dyn Store, surface: &str) -> R<Option<String>> {
    let key = tks_textnorm::match_key(surface);
    for r in store.staged_surface_rows("open")? {
        let q = s(&r, "quote");
        if tks_textnorm::match_key(s(&r, "surface")) == key && !q.is_empty() {
            return Ok(Some(q.to_string()));
        }
    }
    if store.has_table("staged_entities")? {
        let sql = format!(
            "SELECT quote FROM staged_entities WHERE {} AND quote IS NOT NULL ORDER BY doc, surface LIMIT 1",
            store.dialect().ci_eq("surface")
        );
        if let Some(r) = store.query(&sql, &[json!(surface)])?.first() {
            return Ok(row_str(r, "quote").map(str::to_string));
        }
    }
    Ok(None)
}

/// `clarify list [--all]`.
fn list(store: &SqliteStore, show_all: bool, out: &mut dyn Write) -> R<()> {
    tks_engine::extract::refresh_suggestions(store)?;
    let all = store.pending_clarifications()?;
    let (hidden, mut pending): (Vec<Row>, Vec<Row>) = all
        .into_iter()
        .partition(|c| !show_all && tks_candidates::is_generic(s(c, "surface")));
    if !hidden.is_empty() {
        say(
            out,
            &format!(
                "({} generic surface(s) hidden: determiners, pronouns, numbers, dates, URLs; `list --all` shows them)",
                hidden.len()
            ),
        )?;
    }
    if pending.is_empty() {
        return say(out, "queue empty — nothing needs your input");
    }
    say(
        out,
        &format!(
            "{} item(s) need clarification (most-mentioned first):\n",
            pending.len()
        ),
    )?;
    pending.sort_by_dyn(|a, b| {
        count_or(b, "doc_count", 0)
            .cmp(&count_or(a, "doc_count", 0))
            .then_with(|| s(a, "surface").cmp(s(b, "surface")))
    });
    for c in &pending {
        let q = sample_quote(store, s(c, "surface"))?;
        say(out, &fmt_item(c, q.as_deref()))?;
    }
    let items: BTreeMap<String, tks_matcher::Item> = pending
        .iter()
        .map(|c| {
            (
                s(c, "surface").to_string(),
                tks_matcher::Item {
                    docs: tks_matcher::Docs::Count(count_or(c, "doc_count", 1)),
                    type_guess: row_str(c, "type_guess").map(str::to_string),
                },
            )
        })
        .collect_btree();
    let reg = tks_engine::registry::matcher_registry(store)?;
    for g in tks_matcher::cluster_surfaces(&items, Some(&reg), tks_candidates::LIKELY) {
        if g.members.len() > 1 {
            say(
                out,
                &format!(
                    "\n  possibly the same concept (answer once, then alias the others): {}",
                    g.members
                        .iter()
                        .map(|m| py_repr_str(&m.surface))
                        .collect::<Vec<_>>()
                        .join(" | ")
                ),
            )?;
        }
    }
    say(
        out,
        "\nanswer forms: alias:<entity_id> | new:<Type>:<entity_id> | noise",
    )
}

/// `_normalize(answer)`: the dict form of an answer as its text form.
fn normalize(answer: &Value) -> String {
    match answer {
        Value::Object(m) => {
            let get = |k: &str| {
                m.get(k)
                    .map_or_else(|| "None".to_string(), tks_core::pyval::py_str)
            };
            match m.get("action").and_then(Value::as_str) {
                Some("new_entity") => format!("new:{}:{}", get("kind"), get("entity_id")),
                Some("alias") => format!("alias:{}", get("entity_id")),
                Some(a) => a.to_string(),
                None => String::new(),
            }
        }
        Value::String(t) => t.clone(),
        v => tks_core::pyval::py_str(v),
    }
}

/// `_do_resolve(store, surface, answer)`: the answer and its registry log line in one transaction (D90), then one line.
fn do_resolve(
    store: &SqliteStore,
    ws: &Workspace,
    surface: &str,
    answer: &Value,
    out: &mut dyn Write,
) -> R<()> {
    let answer = normalize(answer);
    let (status, entity, kind) = if let Some(e) = answer.strip_prefix("alias:") {
        ("alias", Some(e.to_string()), None)
    } else if let Some(rest) = answer.strip_prefix("new:") {
        let Some((kind, eid)) = rest.split_once(':') else {
            return Err(Stop::Uncaught(
                "ValueError: not enough values to unpack (expected 3, got 2)".into(),
            ));
        };
        ("new_entity", Some(eid.to_string()), Some(kind.to_string()))
    } else if answer == "noise" {
        ("noise", None, None)
    } else {
        return Err(Stop::Exit(format!(
            "bad answer form for {}: {}",
            py_repr_str(surface),
            py_repr_str(&answer)
        )));
    };
    tks_store::in_transaction(store, || {
        store.resolve_clarification(surface, status, entity.as_deref(), kind.as_deref(), &ws.now_iso())?;
        let c = store.resolved_clarification(surface)?.unwrap_or_default();
        ws.append_registry_in(
            &[json!({"surface": surface, "status": c.get("status"), "entity_id": c.get("entity_id"), "kind": c.get("kind")})],
            None,
            Some(store),
        )?;
        Ok(())
    })?;
    say(out, &format!("resolved {} -> {answer}", py_repr_str(surface)))
}

/// `_print_requeue(store)`: the documents whose unresolved surfaces are now resolvable.
fn print_requeue(store: &dyn Store, out: &mut dyn Write) -> R<()> {
    let surfaces = store.query(
        "SELECT surface FROM clarifications WHERE status IN ('alias','new_entity') ORDER BY surface",
        &[],
    )?;
    let mut docs = std::collections::BTreeSet::new();
    for r in &surfaces {
        docs.extend(store.docs_mentioning(s(r, "surface"))?);
    }
    if !store
        .query("SELECT 1 FROM staged_facts WHERE status='open' LIMIT 1", &[])?
        .is_empty()
    {
        say(
            out,
            "\nstaged facts waiting: run  tks --workspace <ws> extract promote  (no re-extraction needed for them)",
        )?;
    }
    if !docs.is_empty() {
        say(
            out,
            "\nre-extract these docs (the glossary now covers their surfaces):",
        )?;
        for d in docs {
            say(out, &format!("  {d}"))?;
        }
    }
    Ok(())
}

/// `clarify.retype` under `TKS.retype_entity` (no key): `(old, new)`; a bad type or an unknown entity ends as the reference's
/// `sys.exit(str(e.args[0]))`.
fn retype(store: &SqliteStore, ws: &Workspace, entity_id: &str, new_type: &str) -> R<(String, String)> {
    let want = new_type.trim().to_lowercase();
    let Some(matched) = tks_ontology::ENTITY_TYPES
        .iter()
        .find(|t| t.to_lowercase() == want)
        .map(|t| (*t).to_string())
    else {
        let mut types: Vec<&str> = tks_ontology::ENTITY_TYPES.to_vec();
        types.sort_unstable();
        return Err(Stop::Exit(format!(
            "unknown type {}; expected one of [{}]",
            py_repr_str(new_type),
            types
                .iter()
                .map(|t| py_repr_str(t))
                .collect::<Vec<_>>()
                .join(", ")
        )));
    };
    if store.entity_type(entity_id)?.is_none() {
        return Err(Stop::Exit(format!("unknown entity {}", py_repr_str(entity_id))));
    }
    let old = tks_store::in_transaction(store, || {
        let old = store.retype_entity(entity_id, &matched, None)?;
        if old != matched {
            ws.append_registry_in(
                &[json!({"surface": entity_id, "status": "retype", "entity_id": entity_id, "kind": matched})],
                None,
                Some(store),
            )?;
        }
        Ok(old)
    })?;
    Ok((old, matched))
}

// ------------------------------------------------------------------------------------------------------------------- _new_main

fn flag(ns: &Map<String, Value>, k: &str) -> bool {
    ns.get(k).is_some_and(|v| v == &json!(true))
}

fn int(ns: &Map<String, Value>, k: &str) -> i64 {
    ns.get(k).and_then(Value::as_i64).unwrap_or(0)
}

fn count(ns: &Map<String, Value>, k: &str) -> usize {
    usize::try_from(int(ns, k)).unwrap_or(0)
}

fn text<'a>(ns: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    ns.get(k).and_then(Value::as_str)
}

fn strs(ns: &Map<String, Value>, k: &str) -> Option<Vec<String>> {
    ns.get(k)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
}

/// `T.analyze(store, include_generic, include_mentions)` with the workspace's backlog policy and pair-score file.
fn analyze(store: &dyn Store, ws: &Workspace, show_all: bool, mentions: bool) -> R<State> {
    let opts = AnalyzeOpts {
        include_generic: show_all,
        include_mentions: mentions,
        backlog: Some(tks_triage::backlog::BacklogCtx::of(ws)),
        score_cache: tks_candidates::score_cache_path(&ws.corpus_out(), "pair_scores.marshal", ws.read_only),
        ..AnalyzeOpts::default()
    };
    Ok(tks_triage::analyze(store, &opts)?)
}

fn parse(cmd: &str, args: &[String], out: &mut dyn Write) -> R<Map<String, Value>> {
    let tree: Value = tks_core::json::parse_str(SPEC).unwrap_or(Value::Null);
    match crate::argparse::parse(&tree[cmd], args) {
        crate::argparse::Parsed::Args(ns) => Ok(ns),
        crate::argparse::Parsed::Exit { code, stdout, stderr } => {
            out.write_all(stdout.as_bytes()).map_err(|e| io(&e))?;
            out.flush().map_err(|e| io(&e))?;
            let _ = std::io::stderr().lock().write_all(stderr.as_bytes());
            Err(Stop::Code(code))
        }
    }
}

#[allow(clippy::too_many_lines)] // the reference's `_new_main`: one dispatcher over the commands
fn new_main(cmd: &str, args: &[String], ws: &Workspace, out: &mut dyn Write) -> R<()> {
    let a = parse(cmd, args, out)?;
    let dry = flag(&a, "dry_run");
    let readonly = matches!(cmd, "queue" | "export" | "stats" | "auto-log")
        || (matches!(cmd, "auto" | "apply" | "backlog") && dry);
    let store = open(ws, readonly)?;
    if matches!(cmd, "queue" | "export" | "stats" | "review") {
        // evidence falls back to the source document's own sentence
        tks_triage::set_default_doc_loader(tks_triage::docs::manifest_loader(ws));
    }
    let log_dir: &Path = &ws.corpus_dir;
    let show_all = flag(&a, "all");
    let kind = text(&a, "kind").unwrap_or("any").to_string();
    match cmd {
        "queue" => {
            let mentions = flag(&a, "mentions");
            let st = analyze(&store, ws, show_all, mentions)?;
            tks_triage::queue::queue_report(
                &store,
                Some(&st),
                count(&a, "n"),
                count(&a, "offset"),
                count(&a, "min_docs"),
                &kind,
                show_all,
                mentions,
                out,
            )?;
        }
        "stats" => {
            let st = analyze(&store, ws, show_all, false)?;
            tks_triage::queue::stats_report(&store, Some(&st), show_all, flag(&a, "by_kind"), out)?;
        }
        "export" => {
            let st = analyze(&store, ws, show_all, false)?;
            let page = PageOpts {
                n: count(&a, "n"),
                offset: count(&a, "offset"),
                min_docs: count(&a, "min_docs"),
                kind,
                show_all,
            };
            let body = tks_triage::bulk::export_markdown(&store, Some(&st), &page)?;
            if let Some(file) = text(&a, "out") {
                std::fs::write(file, body).map_err(|e| file_err(file, &e))?;
                eprintln!("wrote {file}");
            } else {
                out.write_all(body.as_bytes()).map_err(|e| io(&e))?;
            }
        }
        "review" => {
            let stdin = std::io::stdin();
            tks_triage::review::run_review(
                &store,
                &mut stdin.lock(),
                out,
                &tks_triage::review::ReviewOpts {
                    n: count(&a, "n"),
                    resume: flag(&a, "resume"),
                    log_dir: Some(log_dir),
                    min_docs: count(&a, "min_docs"),
                    kind,
                    show_all,
                    actor: None,
                    backlog: Some(tks_triage::backlog::BacklogCtx::of(ws)),
                    score_cache: tks_candidates::score_cache_path(
                        &ws.corpus_out(),
                        "pair_scores.marshal",
                        ws.read_only,
                    ),
                },
            )?;
        }
        "apply" => {
            let file = text(&a, "file").unwrap_or_default();
            let body = std::fs::read_to_string(file).map_err(|e| file_err(file, &e))?;
            let rep = tks_triage::bulk::apply_markdown(
                &store,
                &body,
                &ApplyOpts {
                    dry_run: dry,
                    log_dir: Some(log_dir),
                    actor: None,
                },
                out,
            )?;
            if !rep.errors.is_empty() {
                return Err(Stop::Code(1));
            }
        }
        "undo" => {
            let msgs = tks_triage::undo_last(&store, count(&a, "last"), Some(log_dir))?;
            for m in &msgs {
                say(out, m)?;
            }
            if msgs.is_empty() {
                say(out, "nothing to undo")?;
            }
        }
        "auto" => auto(&store, ws, &a, out)?,
        "backlog" => {
            let docs = strs(&a, "doc");
            let rep = tks_review::backlog::run_with(&store, ws, dry, docs.as_deref(), None)?;
            for l in &rep.printed {
                say(out, l)?;
            }
            if rep.disabled {
                say(
                    out,
                    "backlog rules are off (policies.poc.backlog.enabled, or auto-promotion off / TKS_AUTO=0)",
                )?;
            }
            if flag(&a, "explain") {
                for c in &rep.candidate_rows {
                    let target = c.get("entity_id").filter(|v| truthy(v)).map_or_else(
                        || format!("new {}", tks_core::pyval::py_str(&c["type"])),
                        tks_core::pyval::py_str,
                    );
                    let head: String = c["head"].as_str().unwrap_or_default().chars().take(70).collect();
                    say(
                        out,
                        &format!(
                            "  {:<20} {} -> {target}  ({})",
                            tks_core::pyval::py_str(&c["rule"]),
                            py_repr_str(&head),
                            tks_core::pyval::py_str(&c["reason"])
                        ),
                    )?;
                }
            }
            for (why, n) in rep.skipped_ranked().into_iter().take(12) {
                say(out, &format!("  left open: {n:>5}  {why}"))?;
            }
        }
        "rerun" => rerun(&store, ws, dry, flag(&a, "explain"), out)?,
        "rerun-undo" => {
            let v =
                tks_review::backlog_rerun::rerun_undo(&store, ws, text(&a, "event_id").unwrap_or_default())?;
            say(out, &py_print(&v))?;
        }
        "auto-review" => {
            let stdin = std::io::stdin();
            tks_autopromote::review::auto_review(
                &store,
                int(&a, "n"),
                &mut stdin.lock(),
                out,
                Some(log_dir),
            )?;
        }
        "auto-log" => {
            tks_autopromote::review::auto_log(&store, out, 100)?;
        }
        _ => {}
    }
    Ok(())
}

/// `print(v)`: a string as itself, anything else as its repr.
fn py_print(v: &Value) -> String {
    v.as_str().map_or_else(|| py_repr(v), str::to_string)
}

/// `clarify auto`: the definition rules (`TKS.auto`), then the backlog rules over what is still open, and with `--full` both again
/// until nothing changes.
fn auto(store: &SqliteStore, ws: &Workspace, a: &Map<String, Value>, out: &mut dyn Write) -> R<()> {
    let dry = flag(a, "dry_run");
    let full = flag(a, "full");
    let docs = strs(a, "doc");
    let f = |k: &str| a.get(k).and_then(Value::as_f64);
    let opts = RunOpts {
        docs: tks_autopromote::run::docs_from_manifest(ws, None),
        only_docs: docs.clone(),
        dry_run: dry,
        alias_threshold: f("alias_threshold"),
        new_threshold: f("new_threshold"),
        min_confidence: f("min_confidence"),
        full,
        log_dir: Some(&ws.corpus_dir),
        quiet: false,
    };
    tks_autopromote::run::run(store, ws, &opts, out)?;
    let rep = tks_review::backlog::run_with(store, ws, dry, docs.as_deref(), None)?;
    for l in &rep.printed {
        say(out, l)?;
    }
    if full && !dry {
        let rounds = tks_review::settle::settle(store, ws, 10)?;
        say(
            out,
            &format!(
                "settled in {} more round(s): {}",
                rounds.len(),
                rounds
                    .iter()
                    .map(|r| format!(
                        "{} definition / {} backlog decision(s), {} re-evaluated",
                        r.applied, r.backlog, r.reevaluated
                    ))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
        )?;
    }
    Ok(())
}

/// `f"{s:<width}"` (padding counts characters).
fn ljust(s: &str, width: usize) -> String {
    let n = s.chars().count();
    format!("{s}{}", " ".repeat(width.saturating_sub(n)))
}

/// `clarify rerun [--dry-run [--explain]]`.
fn rerun(store: &SqliteStore, ws: &Workspace, dry: bool, explain: bool, out: &mut dyn Write) -> R<()> {
    let rep = tks_review::backlog_rerun::rerun(store, ws, dry, None, true)?;
    let n = |k: &str| tks_core::pyval::py_str(rep.get(k).unwrap_or(&json!(0)));
    let by_reason = rep
        .get("by_reason")
        .and_then(Value::as_object)
        .map(|m| {
            let mut v: Vec<(&String, &Value)> = m.iter().collect();
            v.sort_by_dyn(|x, y| x.0.cmp(y.0));
            v.iter()
                .map(|(k, c)| format!("{k} {}", tks_core::pyval::py_str(c)))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let tail = if dry {
        String::new()
    } else {
        format!(
            "; retracted {}, refused {}, decided again {} {}; undo: clarify rerun-undo {}",
            n("retracted"),
            n("refused"),
            n("redecided"),
            py_repr(rep.get("redecided_by_rule").unwrap_or(&json!({}))),
            tks_core::pyval::py_str(rep.get("event_id").unwrap_or(&Value::Null))
        )
    };
    say(
        out,
        &format!(
            "{}backlog rerun: {} decision(s) the current rules decide otherwise ({by_reason}); {} left (a later event depends on them){tail}",
            if dry { "DRY-RUN " } else { "" },
            n("candidates"),
            n("blocked_by_later_events")
        ),
    )?;
    if dry && explain {
        for it in rep.get("items").and_then(Value::as_array).into_iter().flatten() {
            let surface: String = it["surface"]
                .as_str()
                .unwrap_or_default()
                .chars()
                .take(70)
                .collect();
            say(
                out,
                &format!(
                    "  {} {} {}",
                    ljust(&tks_core::pyval::py_str(&it["reason"]), 28),
                    ljust(&tks_core::pyval::py_str(&it["entity_id"]), 40),
                    py_repr_str(&surface)
                ),
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{normalize, py_json_indent};
    use serde_json::json;

    #[test]
    fn indent_two_and_ascii_escapes_like_the_reference() {
        let v = json!({"c0": {"members": ["caf\u{e9}", "\u{1f600}"], "choices": {}}, "n": []});
        assert_eq!(
            py_json_indent(&v),
            "{\n  \"c0\": {\n    \"members\": [\n      \"caf\\u00e9\",\n      \"\\ud83d\\ude00\"\n    ],\n    \"choices\": {}\n  },\n  \"n\": []\n}"
        );
    }

    #[test]
    fn answer_dicts_normalize_to_the_text_forms() {
        assert_eq!(
            normalize(&json!({"action": "new_entity", "kind": "Person", "entity_id": "ana"})),
            "new:Person:ana"
        );
        assert_eq!(
            normalize(&json!({"action": "alias", "entity_id": "x"})),
            "alias:x"
        );
        assert_eq!(normalize(&json!({"action": "noise"})), "noise");
        assert_eq!(normalize(&json!("noise")), "noise");
    }
}
