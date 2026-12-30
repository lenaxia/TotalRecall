//! `tks_agent/pull.py`: `next` / `answer`, the work-item queue for an agent that is not a long-lived session. `next` leases items under
//! the answerer's own id, writes each prompt to `<dir>/<work_item_id>.prompt.txt` and says where the answer goes; `answer` submits each
//! file under that id (`actor.id`), writes a repair prompt next to a rejected one (the lease stays), and leases what became ready.

use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use tks_core::SortDyn;
use tks_pull::pyjson::{py_str, str_or_empty, truthy};
use tks_pull::pyrx::Regex;
use tks_sdk::TksError;

use crate::answers::extract_json;
use crate::client::L1;
use crate::drain::{EXTRACTION_KINDS, FlagCache, REVIEW_KIND, repair_prompt};
use crate::pipeline::{dumps_sorted, sha_hex};
use crate::transports::ConfigError;

static ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::constant(r"^[A-Za-z0-9._:@-]{1,128}$", 0));
static WID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::constant(r"(wi_[0-9a-f]{16})", 0));

pub fn check_id(answerer: &str) -> Result<String, ConfigError> {
    let t: Vec<char> = answerer.chars().collect();
    if answerer.is_empty() || ID_RE.match_at(&t, 0).is_none() {
        return Err(ConfigError(
            "--as needs the answerer's id: 1..128 characters of [A-Za-z0-9._:@-] (one id per agent session)"
                .into(),
        ));
    }
    Ok(answerer.to_string())
}

/// `queue_dir(state_dir, answerer, override)` (created, 0700).
pub fn queue_dir(state_dir: &Path, answerer: &str, over: Option<&str>) -> std::io::Result<PathBuf> {
    let d = over.map_or_else(
        || state_dir.join("pull").join(answerer.replace([':', '@'], "_")),
        crate::config::expand_user,
    );
    std::fs::create_dir_all(&d)?;
    let _ = std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700));
    Ok(d)
}

fn write(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_file_name(format!(
        "{}.tmp",
        path.file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
    ));
    tks_pull::make_doc::write_private(&tmp, text)?;
    std::fs::rename(tmp, path)
}

/// `_key(*parts)` = `"pull-" + sha256(json.dumps(parts, sort_keys=True, default=str))[:40]`.
#[must_use]
pub fn key(parts: &Value) -> String {
    format!("pull-{}", sha_hex(&dumps_sorted(parts), 40))
}

/// The queue of one answerer.
pub struct Pull<'a> {
    client: &'a L1,
    pub id: String,
    pub dir: PathBuf,
    pub doc_ids: Vec<String>,
    blocked: Vec<String>,
    lease_seconds: i64,
    kinds: Vec<String>,
    flags: FlagCache<'a>,
}

impl std::fmt::Debug for Pull<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pull")
            .field("id", &self.id)
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

#[allow(clippy::needless_pass_by_value)] // used as `map_err(io)`
fn io(e: std::io::Error) -> TksError {
    TksError::transport(format!("a queue file could not be written ({})", e.kind()))
}

impl<'a> Pull<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        client: &'a L1,
        answerer: &str,
        dir: PathBuf,
        doc_ids: Vec<String>,
        blocked: Vec<String>,
        lease_seconds: i64,
        kinds: Option<Vec<String>>,
    ) -> Result<Self, ConfigError> {
        Ok(Self {
            client,
            id: check_id(answerer)?,
            dir,
            doc_ids,
            blocked,
            lease_seconds: lease_seconds.clamp(30, 3600),
            kinds: kinds.unwrap_or_else(|| {
                EXTRACTION_KINDS
                    .iter()
                    .chain(std::iter::once(&REVIEW_KIND))
                    .map(|s| (*s).to_string())
                    .collect()
            }),
            flags: FlagCache::new(client),
        })
    }

    #[must_use]
    pub fn prompt_path(&self, wid: &str) -> PathBuf {
        self.dir.join(format!("{wid}.prompt.txt"))
    }

    #[must_use]
    pub fn answer_path(&self, wid: &str) -> PathBuf {
        self.dir.join(format!("{wid}.answer.json"))
    }

    fn publish(&self, item: &Value, text: Option<&str>) -> Result<Value, TksError> {
        let wid = str_or_empty(item.get("work_item_id"));
        let prompt = text.map_or_else(
            || str_or_empty(item.get("prompt").and_then(|p| p.get("text"))),
            str::to_string,
        );
        write(&self.prompt_path(&wid), &prompt).map_err(io)?;
        let max = item
            .get("max_attempts")
            .and_then(Value::as_i64)
            .filter(|x| *x != 0)
            .unwrap_or(3);
        let used = item.get("attempts").and_then(Value::as_i64).unwrap_or(0);
        Ok(
            json!({"work_item_id": wid, "kind": item.get("kind").cloned().unwrap_or(Value::Null), "doc_id": item.get("doc_id").cloned().unwrap_or(Value::Null),
                  "step": item.get("inputs").and_then(|i| i.get("step")).cloned().unwrap_or(Value::Null), "prompt_chars": tks_pull::pystr::clen(&prompt),
                  "prompt_file": self.prompt_path(&wid).to_string_lossy(), "answer_file": self.answer_path(&wid).to_string_lossy(),
                  "attempts_left": (max - used).max(0)}),
        )
    }

    fn withheld(&self) -> Result<BTreeSet<String>, TksError> {
        let flagged = self.flags.with_any(&self.blocked)?;
        Ok(if self.doc_ids.is_empty() {
            flagged
        } else {
            flagged.into_iter().filter(|d| self.doc_ids.contains(d)).collect()
        })
    }

    /// The items this answerer holds a live lease on.
    pub fn held(&self) -> Result<Vec<Value>, TksError> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&self.dir)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.file_name().is_some_and(|n| {
                            let n = n.to_string_lossy();
                            n.starts_with("wi_") && n.ends_with(".prompt.txt")
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        files.sort_dyn();
        let mut out = Vec::new();
        for f in files {
            let name = f
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let wid = name.split('.').next().unwrap_or("").to_string();
            let Ok(got) = self.client.call("tasks.get", &json!({"work_item_id": wid})) else {
                continue;
            };
            let w = got.get("work_item").cloned().unwrap_or_else(|| json!({}));
            let ls = w.get("lease").cloned().unwrap_or_else(|| json!({}));
            if w.get("state").and_then(Value::as_str) == Some("leased")
                && ls.get("worker_id").and_then(Value::as_str) == Some(self.id.as_str())
            {
                let text = std::fs::read_to_string(&f).unwrap_or_default();
                out.push(self.publish(&w, Some(&text))?);
            } else {
                let _ = std::fs::remove_file(&f);
            }
        }
        Ok(out)
    }

    /// Lease up to `max_items` steps (held ones count).
    pub fn next(&mut self, max_items: i64) -> Result<Value, TksError> {
        let withheld = self.withheld()?;
        let mut items = self.held()?;
        if !self.doc_ids.is_empty() {
            // LG-1: `--docs D` answers items of D only; a lease held on another document stays held (and counted by the server)
            items.retain(|i| self.doc_ids.contains(&str_or_empty(i.get("doc_id"))));
        }
        let mut waiting = Vec::new();
        let room = 10.min(max_items - i64::try_from(items.len()).unwrap_or(0));
        if room > 0 {
            let held_docs: BTreeSet<String> = items.iter().map(|i| str_or_empty(i.get("doc_id"))).collect();
            let mut args = Map::new();
            args.insert("worker".into(), json!({"id": self.id, "kind": "agent"}));
            args.insert("kinds".into(), json!(self.kinds));
            args.insert("max_items".into(), json!(room));
            args.insert("lease_seconds".into(), json!(self.lease_seconds));
            let mut sel: Option<Vec<String>> = None;
            if self.doc_ids.is_empty() {
                let ex: BTreeSet<&String> = withheld.iter().chain(held_docs.iter()).collect();
                if !ex.is_empty() {
                    args.insert(
                        "exclude_doc_ids".into(),
                        json!(ex.into_iter().collect::<Vec<_>>()),
                    );
                }
            } else {
                let s: Vec<String> = self
                    .doc_ids
                    .iter()
                    .filter(|d| !withheld.contains(*d) && !held_docs.contains(*d))
                    .cloned()
                    .collect();
                args.insert("doc_ids".into(), json!(s));
                sel = Some(s);
            }
            if sel.as_ref().is_none_or(|s| !s.is_empty()) {
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos());
                let k = key(&json!([
                    "next",
                    self.id,
                    Value::Object(args.clone()),
                    std::process::id(),
                    nanos.to_string()
                ]));
                args.insert("idempotency_key".into(), json!(k));
                let r = self.client.call("tasks.next", &Value::Object(args))?;
                for it in r
                    .get("items")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
                {
                    items.push(self.publish(&it, None)?);
                }
                for w in r
                    .get("waiting")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
                {
                    let reason = w.get("reason").cloned().unwrap_or(Value::Null);
                    let why = match reason.as_str() {
                        Some("blocked_by_dependencies") => json!(
                            "its review must be answered by another answerer (you answered its extraction)"
                        ),
                        Some("all_leased") => json!("leased by another answerer"),
                        _ => reason,
                    };
                    waiting
                        .push(json!({"doc_id": w.get("doc_id").cloned().unwrap_or(Value::Null), "why": why}));
                }
            }
        }
        Ok(
            json!({"answerer": self.id, "items": items, "waiting": waiting, "withheld": withheld.into_iter().collect::<Vec<_>>(), "dir": self.dir.to_string_lossy()}),
        )
    }

    /// `read_answer(path, wid)` -> (work item id, answer object, why).
    #[must_use]
    pub fn read_answer(path: &Path, wid: Option<&str>) -> (Option<String>, Option<Value>, Option<String>) {
        let raw = if path.as_os_str() == "-" {
            String::new()
        } else {
            std::fs::read_to_string(path).unwrap_or_default()
        };
        Self::parse_answer(path, &raw, wid)
    }

    /// The answer of `raw`, the text read from `path` (`read_answer` without the read).
    #[must_use]
    pub fn parse_answer(
        path: &Path,
        raw: &str,
        wid: Option<&str>,
    ) -> (Option<String>, Option<Value>, Option<String>) {
        let raw = raw.to_string();
        let env: Option<Value> = tks_core::json::parse_str(&raw).ok();
        let mut wid = wid.map(str::to_string).filter(|w| !w.is_empty());
        let (obj, why) = match env {
            Some(Value::Object(e))
                if e.contains_key("answer")
                    && e.keys()
                        .all(|k| matches!(k.as_str(), "work_item_id" | "answer" | "answered_by")) =>
            {
                if let Some(w) = e.get("work_item_id").filter(|v| truthy(v)) {
                    wid = Some(py_str(w));
                }
                match &e["answer"] {
                    Value::Object(o) => (Some(Value::Object(o.clone())), None),
                    _ => (None, Some("the answer must be a JSON object".to_string())),
                }
            }
            _ => {
                let (o, w) = extract_json(&raw);
                (o.map(Value::Object), w)
            }
        };
        if wid.is_none() {
            let name: Vec<char> = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default()
                .chars()
                .collect();
            wid = WID_RE.search(&name).and_then(|m| m.text(&name, 1));
        }
        (wid, obj, why)
    }

    pub fn answer(&self, files: &[String], item: Option<&str>) -> Result<Value, crate::pipeline::PipeError> {
        self.answer_with(files, item, &|_| {})
    }

    /// `answer`, with `during` called after a file is read and before it is checked again (a class test's stand-in for a write that
    /// lands while `answer` runs). PC-4: the file is read once; after the submit its text is read again, and when the answer it holds
    /// now differs from the one submitted, the result carries `changed_after_read` (the stored answer is the earlier version).
    pub fn answer_with(
        &self,
        files: &[String],
        item: Option<&str>,
        during: &dyn Fn(&Path),
    ) -> Result<Value, crate::pipeline::PipeError> {
        let mut results = Vec::new();
        for f in files {
            let path = crate::config::expand_user(f);
            if path.as_os_str() != "-" && !path.exists() {
                return Err(crate::pipeline::PipeError::Uncaught(format!(
                    "FileNotFoundError: [Errno 2] No such file or directory: {}",
                    py_repr(&json!(path.to_string_lossy()))
                )));
            }
            let read_at = std::time::SystemTime::now();
            let raw = if path.as_os_str() == "-" {
                String::new()
            } else {
                std::fs::read_to_string(&path).unwrap_or_default()
            };
            let (wid, obj, why) = Self::parse_answer(&path, &raw, item);
            let mut res = Map::new();
            res.insert("file".into(), json!(path.to_string_lossy()));
            res.insert("work_item_id".into(), json!(wid));
            let Some(wid) = wid else {
                res.insert("outcome".into(), json!("error"));
                res.insert(
                    "message".into(),
                    json!("no work item id: name the file <work_item_id>.answer.json or use --item"),
                );
                results.push(Value::Object(res));
                continue;
            };
            let Some(obj) = obj.filter(|o| o.as_object().is_some_and(|m| !m.is_empty())) else {
                res.insert("outcome".into(), json!("error"));
                res.insert(
                    "message".into(),
                    json!(format!(
                        "no usable JSON object ({}); nothing was submitted",
                        why.unwrap_or_else(|| "empty object".into())
                    )),
                );
                results.push(Value::Object(res));
                continue;
            };
            let sub = self.submit(&wid, &obj)?;
            if let Value::Object(s) = sub {
                res.extend(s);
            }
            during(&path);
            if let Some(changed) = changed_after_read(&path, &raw, &obj, read_at) {
                res.insert("changed_after_read".into(), changed);
            }
            if res.get("outcome").and_then(Value::as_str) == Some("accepted")
                && path
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().ends_with(".answer.json"))
                && path.parent() == Some(self.dir.as_path())
            {
                let _ = std::fs::remove_file(&path);
            }
            results.push(Value::Object(res));
        }
        Ok(json!({"answerer": self.id, "results": results}))
    }

    fn submit(&self, wid: &str, obj: &Value) -> Result<Value, TksError> {
        let w = match self.client.call("tasks.get", &json!({"work_item_id": wid})) {
            Ok(r) => r.get("work_item").cloned().unwrap_or_else(|| json!({})),
            Err(e) => {
                return Ok(json!({"outcome": "error", "message": format!("{}: {}", e.code, e.message)}));
            }
        };
        let ls = w.get("lease").cloned().unwrap_or_else(|| json!({}));
        if w.get("state").and_then(Value::as_str) != Some("leased")
            || ls.get("worker_id").and_then(Value::as_str) != Some(self.id.as_str())
        {
            let state = w.get("state").map_or_else(|| "None".to_string(), py_str);
            return Ok(
                json!({"outcome": "error", "message": format!("the item is {state} and not leased by {}; run `next --as {}`", self.id, self.id)}),
            );
        }
        let lease_id = ls.get("lease_id").cloned().unwrap_or(Value::Null);
        let mut args = Map::new();
        args.insert("work_item_id".into(), json!(wid));
        args.insert("lease_id".into(), lease_id.clone());
        args.insert("response".into(), obj.clone());
        args.insert(
            "actor".into(),
            json!({"kind": "agent", "id": self.id, "on_behalf_of": null}),
        );
        args.insert(
            "idempotency_key".into(),
            json!(key(&json!([
                "submit",
                wid,
                lease_id,
                w.get("attempts").cloned().unwrap_or(Value::Null),
                obj
            ]))),
        );
        if let Some(t) = w.get("step_token").filter(|v| truthy(v)) {
            args.insert("step_token".into(), t.clone());
        }
        let r = match self.client.call("tasks.submit", &Value::Object(args)) {
            Ok(r) => r,
            Err(e) => return Ok(json!({"outcome": "refused", "code": e.code, "message": e.message})),
        };
        if r.get("accepted").is_some_and(truthy) {
            let _ = std::fs::remove_file(self.prompt_path(wid));
            return Ok(
                json!({"outcome": "accepted", "kind": w.get("kind").cloned().unwrap_or(Value::Null), "doc_id": w.get("doc_id").cloned().unwrap_or(Value::Null),
                             "effects": r.get("effects").cloned().unwrap_or(Value::Null)}),
            );
        }
        let raw_issues = r
            .get("issues")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let issues: Vec<Value> = raw_issues
            .iter()
            .map(|i| json!({"code": i.get("code").cloned().unwrap_or(Value::Null), "path": i.get("path").cloned().unwrap_or(Value::Null), "message": i.get("message").cloned().unwrap_or(Value::Null)}))
            .collect();
        if r.get("state").and_then(Value::as_str) == Some("leased") {
            let text = self
                .client
                .call("tasks.get", &json!({"work_item_id": wid, "include_prompt": true}))
                .ok()
                .and_then(|g| {
                    g.get("work_item")
                        .and_then(|w| w.get("prompt"))
                        .and_then(|p| p.get("text"))
                        .filter(|v| truthy(v))
                        .map(py_str)
                });
            if let Some(t) = text {
                write(&self.prompt_path(wid), &repair_prompt(&t, obj, &raw_issues)).map_err(io)?;
            }
        }
        Ok(
            json!({"outcome": "rejected", "kind": w.get("kind").cloned().unwrap_or(Value::Null), "doc_id": w.get("doc_id").cloned().unwrap_or(Value::Null), "issues": issues,
                  "attempts_left": r.get("attempts_left").cloned().unwrap_or(Value::Null), "state": r.get("state").cloned().unwrap_or(Value::Null)}),
        )
    }
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).map_or_else(|| "None".to_string(), py_str)
}

/// `format_next(res, hint)`.
#[must_use]
pub fn format_next(res: &Value, hint: &str) -> String {
    let mut lines = Vec::new();
    let items = res["items"].as_array().cloned().unwrap_or_default();
    for i in &items {
        lines.push(format!(
            "PROMPT {}  {} {} {}  {} chars  attempts left {}",
            s(i, "work_item_id"),
            s(i, "kind"),
            s(i, "doc_id"),
            s(i, "step"),
            s(i, "prompt_chars"),
            s(i, "attempts_left")
        ));
        lines.push(format!("  read   {}", s(i, "prompt_file")));
        lines.push(format!(
            "  write  {}   (ONE JSON object, the answer the prompt asks for)",
            s(i, "answer_file")
        ));
    }
    let waiting = res["waiting"].as_array().cloned().unwrap_or_default();
    for w in &waiting {
        lines.push(format!("WAITING {}: {}", s(w, "doc_id"), s(w, "why")));
    }
    let withheld = res["withheld"].as_array().map_or(0, Vec::len);
    if withheld > 0 {
        lines.push(format!(
            "withheld: {withheld} document(s) with a blocked flag (safety.blocked_flags)"
        ));
    }
    if !items.is_empty() {
        lines.push(format!(
            "then: tks agent {hint}answer --as {} {}/*.answer.json",
            s(res, "answerer"),
            s(res, "dir")
        ));
    } else if waiting.is_empty() {
        lines.push(format!("nothing to answer. Finish with: tks agent {hint}run --docs <doc ids>   (reconcile + apply; no transport needed)"));
    }
    lines.join("\n")
}

/// Python's `str()` of a JSON-like value as the reference prints it inside a line (dicts / lists with single quotes).
#[must_use]
pub fn py_repr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(_) => py_str(v),
        Value::String(s) => {
            let q = if s.contains('\'') && !s.contains('"') {
                '"'
            } else {
                '\''
            };
            let mut out = String::from(q);
            for c in s.chars() {
                match c {
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if c == q => {
                        out.push('\\');
                        out.push(c);
                    }
                    c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                        out.push_str(&format!("\\x{:02x}", c as u32));
                    }
                    c => out.push(c),
                }
            }
            out.push(q);
            out
        }
        Value::Array(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(m) => format!(
            "{{{}}}",
            m.iter()
                .map(|(k, x)| format!("{}: {}", py_repr(&json!(k)), py_repr(x)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// `str(x)` for a line: a string as itself, a container as its repr.
#[must_use]
pub fn py_fmt(v: &Value) -> String {
    match v {
        Value::Array(_) | Value::Object(_) => py_repr(v),
        _ => s(&json!({"x": v}), "x"),
    }
}

/// PC-4: `Some({read_at, modified_at})` when the answer file at `path` now holds a different answer than `submitted`, the one parsed
/// from `raw` (read at `read_at`): a write that had not landed when `answer` read the file. A missing file (an accepted answer in the
/// queue directory is deleted), the same bytes, or the same answer written differently (whitespace, key order) is no change.
#[must_use]
pub fn changed_after_read(
    path: &Path,
    raw: &str,
    submitted: &Value,
    read_at: std::time::SystemTime,
) -> Option<Value> {
    if path.as_os_str() == "-" {
        return None;
    }
    let now = std::fs::read_to_string(path).ok()?;
    if now == raw {
        return None;
    }
    let (_, obj, _) = Pull::parse_answer(path, &now, None);
    if obj.as_ref() == Some(submitted) {
        return None;
    }
    let stamp = |t: std::time::SystemTime| {
        let d = t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let whole = tks_pull::make_doc::iso_of(i64::try_from(d.as_secs()).unwrap_or(0));
        format!("{}.{:03}Z", whole.trim_end_matches('Z'), d.subsec_millis())
    };
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    Some(json!({"read_at": stamp(read_at), "modified_at": modified.map(stamp)}))
}

/// `format_answer(res)`.
#[must_use]
pub fn format_answer(res: &Value) -> String {
    let mut lines = Vec::new();
    for r in res["results"].as_array().cloned().unwrap_or_default() {
        if let Some(c) = r.get("changed_after_read") {
            lines.push(format!(
                "CHANGED_AFTER_READ {}: the file changed after `answer` read it (read {}, written {}); the stored answer is the \
                 earlier version. Tell the operator; write a file and wait until the write has returned before `answer` (docs/sop/drain.md).",
                s(&r, "file"),
                s(c, "read_at"),
                s(c, "modified_at")
            ));
        }
        let outcome = str_or_empty(r.get("outcome"));
        let id = r
            .get("work_item_id")
            .filter(|v| truthy(v))
            .map_or_else(|| s(&r, "file"), py_str);
        let head = format!("{} {id}", outcome.to_uppercase());
        match outcome.as_str() {
            "accepted" => lines.push(format!(
                "{head}  {} {}  effects {}",
                s(&r, "kind"),
                s(&r, "doc_id"),
                py_fmt(r.get("effects").unwrap_or(&Value::Null))
            )),
            "rejected" => {
                lines.push(format!(
                    "{head}  {} {}  attempts left {}; the repair prompt is in the prompt file",
                    s(&r, "kind"),
                    s(&r, "doc_id"),
                    s(&r, "attempts_left")
                ));
                for i in r["issues"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .take(20)
                {
                    let path = i
                        .get("path")
                        .filter(|v| truthy(v))
                        .map_or_else(String::new, py_str);
                    lines.push(format!("  - {} {path}: {}", s(i, "code"), s(i, "message")));
                }
            }
            _ => {
                let code = r.get("code").map_or_else(String::new, py_str);
                let msg = r.get("message").map_or_else(String::new, py_str);
                lines.push(tks_pull::pystr::rstrip(&format!("{head}  {code} {msg}")).to_string());
            }
        }
    }
    lines.join("\n")
}
