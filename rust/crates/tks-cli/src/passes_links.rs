//! `tks passes_links [--workspace DIR] plan [--docs ...] [--allow-flag F] | status | next --worker W [--n N] --out DIR | submit DIR |
//! show WORK_ITEM` = `python3 -m tks.cli.passes_links ...`: the links step's work items (an agent answers them: `next` writes prompts,
//! `submit` reads answers). The parser is the reference's (`data/passes_links.json`), so usage, help and error texts are byte-identical;
//! an uncaught refusal ends as the reference's last traceback line (exit 1).

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use tks_core::CollectBTree;

use serde_json::{Map, Value, json};
use tks_store::{Store as _, row_str};
use tks_tasks::Tasks;
use tks_workspace::Workspace;

const SPEC: &str = include_str!(concat!(env!("OUT_DIR"), "/passes_links.json"));

fn say(s: &str) {
    let _ = writeln!(std::io::stdout().lock(), "{s}");
}

enum Fail {
    /// an uncaught `TksError` (code, message)
    Tks(String, String),
    /// any other exception: its traceback's last line
    Other(String),
}

impl From<tks_core::Error> for Fail {
    fn from(e: tks_core::Error) -> Self {
        Self::Tks(e.code.as_str().to_string(), e.message)
    }
}

fn io(e: &std::io::Error) -> Fail {
    Fail::Other(format!("OSError: {e}"))
}

fn read_json(p: &Path) -> Result<Value, Fail> {
    let t = std::fs::read_to_string(p).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Fail::Other(format!(
                "FileNotFoundError: [Errno 2] No such file or directory: '{}'",
                p.display()
            ))
        } else {
            io(&e)
        }
    })?;
    tks_core::json::parse_str(&t).map_err(|e| Fail::Other(format!("json.decoder.JSONDecodeError: {e}")))
}

fn write_index(p: &Path, index: &Map<String, Value>) -> Result<(), Fail> {
    let v = tks_core::pyval::sorted_keys(&Value::Object(index.clone()));
    std::fs::write(p, tks_core::pyjson::dumps_indent(&v, 1)).map_err(|e| io(&e))
}

#[allow(clippy::too_many_lines, clippy::single_match_else)] // the reference's main, command by command
fn go(ns: &Map<String, Value>) -> Result<u8, Fail> {
    let s = |k: &str| ns.get(k).and_then(Value::as_str);
    let cmd = s("cmd").unwrap_or_default().to_string();
    let ws = match s("workspace") {
        Some(w) => Workspace::open(Path::new(w), false, None)?,
        None => {
            let env: std::collections::BTreeMap<String, String> = std::env::vars().collect_btree();
            Workspace::from_env(&std::env::current_dir().map_err(|e| io(&e))?, &env)?
        }
    };
    let store = ws.open_store_raw(false)?;
    let t = Tasks::new(&store, &ws, tks_tasks::PassConfig::default())?;
    let _lock = if matches!(cmd.as_str(), "plan" | "next" | "submit") {
        Some(ws.lock(120.0, 0.05)?)
    } else {
        None
    };
    match cmd.as_str() {
        "plan" => {
            let docs: Option<Vec<String>> = ns
                .get("docs")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect());
            let allow: Vec<String> = ns
                .get("allow_flag")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default();
            let mut res = t.links_plan(docs.as_deref(), &allow, None)?;
            let n = res["work_item_ids"].as_array().map_or(0, Vec::len);
            res["work_item_ids"] = json!(n);
            say(&tks_core::pyjson::dumps_indent(&res, 1));
        }
        "status" => {
            let mut by = Map::new();
            let mut total = 0i64;
            for r in store.query(
                "SELECT state, COUNT(*) n FROM work_items WHERE kind=? GROUP BY state ORDER BY state",
                &[json!(tks_tasks::links::KIND)],
            )? {
                let n = r.get("n").and_then(Value::as_i64).unwrap_or(0);
                total += n;
                by.insert(row_str(&r, "state").unwrap_or_default().to_string(), json!(n));
            }
            say(&tks_core::pyjson::dumps_indent(
                &json!({"kind": tks_tasks::links::KIND, "by_state": by, "total": total}),
                1,
            ));
        }
        "show" => {
            let row = t.need(s("work_item_id").unwrap_or_default())?;
            say(&t.links_prompt_of(&row, None)?);
        }
        "next" => {
            let out = PathBuf::from(s("out").unwrap_or_default());
            std::fs::create_dir_all(&out).map_err(|e| io(&e))?;
            let mentions = tks_tasks::links::Mentions::new(&store)?;
            let worker_id = s("worker").unwrap_or_default().to_string();
            let worker = json!({"id": worker_id, "kind": "agent"});
            t.reclaim()?;
            let ip = out.join("index.json");
            let mut index: Map<String, Value> = if ip.exists() {
                read_json(&ip)?.as_object().cloned().unwrap_or_default()
            } else {
                Map::new()
            };
            let held = store
                .query(
                    "SELECT COUNT(*) n FROM leases WHERE worker_id=? AND released_at IS NULL ORDER BY 1",
                    &[json!(worker_id)],
                )?
                .first()
                .and_then(|r| r.get("n").and_then(Value::as_i64))
                .unwrap_or(0);
            let n = ns.get("n").and_then(Value::as_i64).unwrap_or(5);
            let room = 0.max(n.min(tks_tasks::tasks::WORKER_MAX_LEASES - held));
            let mut got = 0i64;
            for row in t.links_pending_rows(None)? {
                if got >= room {
                    break;
                }
                if row_str(&row, "state") != Some("pending") {
                    continue;
                }
                let Some(ls) = t.take_lease(&row, &worker, 3600)? else {
                    continue;
                };
                let wid = row_str(&row, "work_item_id").unwrap_or_default().to_string();
                std::fs::write(
                    out.join(format!("{wid}.prompt.txt")),
                    t.links_prompt_of(&row, Some(&mentions))?,
                )
                .map_err(|e| io(&e))?;
                let inputs: Value =
                    tks_core::json::parse_str(row_str(&row, "inputs").unwrap_or("{}")).unwrap_or(Value::Null);
                index.insert(
                    wid,
                    json!({"lease_id": ls.get("lease_id").cloned().unwrap_or(Value::Null), "worker": worker_id,
                           "doc_id": row.get("doc_id").cloned().unwrap_or(Value::Null), "chunk": inputs["chunk"]}),
                );
                got += 1;
            }
            write_index(&ip, &index)?;
            say(&format!("leased {got} item(s) into {}", out.display()));
        }
        _ => {
            let d = PathBuf::from(s("dir").unwrap_or_default());
            let ip = d.join("index.json");
            let mut index: Map<String, Value> = read_json(&ip)?.as_object().cloned().unwrap_or_default();
            let (mut ok, mut bad) = (0, 0);
            let ids: Vec<String> = index
                .keys()
                .cloned()
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect();
            for wid in ids {
                let ent = index[&wid].clone();
                let f = d.join(format!("{wid}.json"));
                if ent.get("done").is_some_and(tks_core::pyval::truthy) || !f.exists() {
                    continue;
                }
                let sv = |k: &str| ent.get(k).map(tks_core::pyval::py_str).unwrap_or_default();
                let (item, ls) = t.check_lease(&wid, &sv("lease_id"), Some(&sv("worker")))?;
                let text = std::fs::read_to_string(&f).map_err(|e| io(&e))?;
                let res = t.links_submit(&item, &ls, &Value::String(text))?;
                let chunk = sv("chunk");
                let doc = sv("doc_id");
                if res.get("accepted").is_some_and(tks_core::pyval::truthy) {
                    ok += 1;
                    if let Some(e) = index.get_mut(&wid).and_then(Value::as_object_mut) {
                        e.insert("done".into(), json!(true));
                    }
                    say(&format!(
                        "{wid} {doc}:{chunk} accepted ({} facts)",
                        tks_core::pyval::py_str(&res["effects"]["facts_stored"])
                    ));
                } else {
                    bad += 1;
                    let msgs: Vec<String> = res["issues"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|i| tks_core::pyval::py_str(&i["message"]))
                        .collect();
                    say(&format!("{wid} {doc}:{chunk} REJECTED: {}", msgs.join("; ")));
                }
            }
            write_index(&ip, &index)?;
            say(&format!("accepted {ok}, rejected {bad}"));
            return Ok(u8::from(bad > 0));
        }
    }
    Ok(0)
}

/// Run `passes_links ARGS`.
pub fn run(args: &[String]) -> ExitCode {
    static TREE: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    let tree = TREE.get_or_init(|| tks_core::json::parse_str(SPEC).unwrap_or(Value::Null));
    let ns = match crate::argparse::parse(tree, args) {
        crate::argparse::Parsed::Exit { code, stdout, stderr } => {
            let _ = std::io::stdout().lock().write_all(stdout.as_bytes());
            let _ = std::io::stderr().lock().write_all(stderr.as_bytes());
            return ExitCode::from(code);
        }
        crate::argparse::Parsed::Args(ns) => ns,
    };
    match go(&ns) {
        Ok(c) => ExitCode::from(c),
        Err(Fail::Tks(code, msg)) => {
            eprintln!(
                "{}",
                tks_core::cli::error_line(&format!("TksError: {code}: {msg}"))
            );
            ExitCode::from(1)
        }
        Err(Fail::Other(line)) => {
            eprintln!("{}", tks_core::cli::error_line(&line));
            ExitCode::from(1)
        }
    }
}
