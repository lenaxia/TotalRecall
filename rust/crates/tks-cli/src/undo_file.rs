//! The undo-file convention of the fact-row maintenance commands `rebind-facts` (SF-4) and `staged recheck` (PF-4), D3F-7..D3F-9
//! (debt-pass3 Q3-1, Q3-4, Q3-6, Q3-9..Q3-11):
//!
//! * the mode is `--dry-run` or `--undo-file FILE`, exactly one (both, or neither, is a usage error);
//! * an existing `--undo-file` path is refused before the transaction, and the file is written atomically (a temporary file in the
//!   same directory, then a rename), so re-running an apply line never replaces a real undo file;
//! * the file carries `kind`, `version`, `workspace` and `at` before the command's own keys; `undo FILE` refuses a file of another
//!   kind, a saved `--dry-run` output and a file written for another workspace (W-1), and accepts a file without `kind` (written
//!   before D3F-9, like the live `swap23/rebind-f1.json`);
//! * exit 0 ok, 1 a refusal or a runtime error, 2 a usage error; an unknown flag is a usage error;
//! * after an apply, one stderr line names the undo command.

use serde_json::{Map, Value, json};
use std::path::Path;
use std::process::ExitCode;

/// The version of the undo-file header.
pub const VERSION: u64 = 1;

/// Why a command stopped: a usage error (exit 2) or a refusal / runtime error (exit 1).
#[derive(Debug)]
pub enum Fail {
    Usage(String),
    Refused(String),
}

impl From<String> for Fail {
    fn from(m: String) -> Self {
        Fail::Refused(m)
    }
}

impl From<&str> for Fail {
    fn from(m: &str) -> Self {
        Fail::Refused(m.to_string())
    }
}

/// The exit of a command named `cmd` (its messages go to stderr as `tks <cmd>: ...`).
pub fn exit(cmd: &str, r: Result<(), Fail>) -> ExitCode {
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(Fail::Refused(m)) => {
            eprintln!("tks {cmd}: {m}");
            ExitCode::from(1)
        }
        Err(Fail::Usage(m)) => {
            eprintln!("tks {cmd}: {m}");
            ExitCode::from(2)
        }
    }
}

/// Refuse an argument that is neither one of `bare` nor one of `valued` (with its value), and a stray word.
pub fn check_flags(args: &[String], bare: &[&str], valued: &[&str], usage: &str) -> Result<(), Fail> {
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if valued.contains(&a) {
            if args.get(i + 1).is_none() {
                return Err(Fail::Usage(format!("{usage}{a} needs a value")));
            }
            i += 2;
            continue;
        }
        if !bare.contains(&a) {
            return Err(Fail::Usage(format!("{usage}unrecognized arguments: {a}")));
        }
        i += 1;
    }
    Ok(())
}

/// The mode of an apply: `Some(FILE)` to write, `None` for a dry run. Both or neither is a usage error.
pub fn mode<'a>(dry: bool, undo: Option<&'a str>, usage: &str) -> Result<Option<&'a str>, Fail> {
    match (dry, undo) {
        (true, None) => Ok(None),
        (false, Some(u)) => Ok(Some(u)),
        (true, Some(_)) => Err(Fail::Usage(format!(
            "{usage}--dry-run and --undo-file together: a dry run writes no undo file; pass one of them"
        ))),
        (false, None) => Err(Fail::Usage(usage.trim_end().to_string())),
    }
}

/// Refuse an undo file path that exists already (before the transaction starts).
pub fn refuse_existing(path: &str) -> Result<(), Fail> {
    if Path::new(path).exists() {
        return Err(Fail::Refused(format!(
            "undo file {path} exists: it may be the undo of an earlier apply; pass a new path"
        )));
    }
    Ok(())
}

/// `{kind, version, workspace, at}` followed by every key of `out`.
pub fn with_header(kind: &str, root: &Path, out: &Value) -> Value {
    let now = tks_store::fixed_now().unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_secs()).ok())
            .unwrap_or(0)
    });
    let at = chrono::DateTime::from_timestamp(now, 0)
        .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_default();
    let mut m = Map::new();
    m.insert("kind".into(), json!(kind));
    m.insert("version".into(), json!(VERSION));
    m.insert("workspace".into(), json!(root.display().to_string()));
    m.insert("at".into(), json!(at));
    for (k, v) in out.as_object().into_iter().flatten() {
        m.insert(k.clone(), v.clone());
    }
    Value::Object(m)
}

/// Write `v` to `path` atomically: the parent directory is created, a temporary file in it is written, then renamed. Refuses a path
/// that exists by now.
pub fn write_new(path: &str, v: &Value) -> Result<(), String> {
    let p = Path::new(path);
    if let Some(d) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d).map_err(|x| format!("create {}: {x}", d.display()))?;
    }
    if p.exists() {
        return Err(format!("undo file {path} exists"));
    }
    let tmp = format!("{path}.tmp-{}", std::process::id());
    std::fs::write(&tmp, tks_core::pyjson::dumps_indent(v, 1)).map_err(|x| format!("write {tmp}: {x}"))?;
    std::fs::rename(&tmp, p).map_err(|x| {
        let _ = std::fs::remove_file(&tmp);
        format!("rename {tmp} to {path}: {x}")
    })
}

/// Two paths name one directory (both canonicalised; a path that cannot be resolved compares as written).
pub fn same_dir(a: &Path, b: &Path) -> bool {
    let c = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    c(a) == c(b)
}

/// Read an undo file for `kind` in the workspace `root`: refuse a file of another kind, a saved dry run, and a file with a `kind`
/// whose `workspace` is not `root` (W-1, debt4-fix D4F-4: a copy and live that ran the same command have the same ids, so a copy's
/// rehearsal file would undo live); accept a file without `kind` (written before D3F-9, it has no `workspace` either).
pub fn read_undo(path: &str, kind: &str, root: &Path) -> Result<Value, Fail> {
    let text = std::fs::read_to_string(path).map_err(|x| format!("read {path}: {x}"))?;
    let doc: Value = tks_core::json::parse_str(&text).map_err(|x| format!("{path}: {x}"))?;
    if !doc.is_object() {
        return Err(Fail::Refused(format!("{path}: not an undo file")));
    }
    if let Some(k) = doc.get("kind")
        && k.as_str() != Some(kind)
    {
        return Err(Fail::Refused(format!(
            "{path}: an undo file of kind {k}, not {kind:?}"
        )));
    }
    if doc.get("dry_run") == Some(&json!(true)) {
        return Err(Fail::Refused(format!(
            "{path}: the output of a --dry-run, which changed nothing; it is no undo file"
        )));
    }
    if doc.get("kind").is_some() {
        let w = doc.get("workspace").and_then(Value::as_str);
        if !w.is_some_and(|w| same_dir(Path::new(w), root)) {
            return Err(Fail::Refused(format!(
                "{path} was written for workspace {}, not {}: the ids are the same on a copy and on live, so an undo file only \
                 undoes the workspace it was written in",
                w.unwrap_or("?"),
                root.display()
            )));
        }
    }
    Ok(doc)
}
