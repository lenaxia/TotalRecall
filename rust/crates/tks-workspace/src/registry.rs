//! The registry log (`<corpus>/registry_log.jsonl`): append-only JSON lines, the replayable record of every decision a human or
//! the automation made (`docs/STATE.md`). `append` is the one writer; `read` is what `seed` replays.

use crate::workspace::Workspace;
use serde_json::Value;
use std::path::Path;
use tks_core::{Error, ErrorCode};

type Result<T> = std::result::Result<T, Error>;

impl Workspace {
    /// Append events (JSON objects) to the registry log of THIS workspace (or of `log_dir`), one line each, with the envelope
    /// (`event_id`, `actor`, `decided_at`; `tks.registry_log.stamp`); returns the lines written. The log is append-only.
    pub fn append_registry(&self, events: &[Value], log_dir: Option<&Path>) -> Result<Vec<String>> {
        self.append_registry_in(events, log_dir, None)
    }

    /// As [`Workspace::append_registry`]; given the `store` of a unit of work in progress, the file is remembered first so a
    /// rollback restores it (`Store::note_log_change`).
    pub fn append_registry_in(
        &self,
        events: &[Value],
        log_dir: Option<&Path>,
        store: Option<&dyn tks_store::Store>,
    ) -> Result<Vec<String>> {
        let dir = log_dir.unwrap_or(&self.corpus_dir);
        let now = store.map_or_else(|| self.now_iso(), tks_store::Store::now_iso);
        tks_registry::append(
            &dir.join("registry_log.jsonl"),
            events,
            store,
            self.actor.as_deref(),
            &now,
        )
    }

    /// The sequence number the NEXT appended event gets: its 1-based line number in the registry log (non-blank lines; no lines
    /// gives 1). Part of the content-based ids of automatic decisions (D90).
    pub fn registry_next_seq(&self, log_dir: Option<&Path>) -> Result<usize> {
        next_seq(log_dir.unwrap_or(&self.corpus_dir))
    }

    /// The number of non-empty lines of the registry log (0 when it does not exist).
    pub fn registry_lines(&self) -> Result<usize> {
        Ok(read_registry(&self.corpus_dir)?.len())
    }
}

/// `registry_next_seq` of a log directory. A torn last line (no newline) is not counted: the next append moves it aside (D04).
pub fn next_seq(dir: &Path) -> Result<usize> {
    let path = dir.join("registry_log.jsonl");
    if !path.exists() {
        return Ok(1);
    }
    let text = tks_registry::log::read_text(&path)?;
    Ok(tks_registry::log::complete_lines(&text)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .count()
        + 1)
}

/// Every event of `<corpus>/registry_log.jsonl` with its raw line, in log order (blank lines skipped; empty when the file does
/// not exist). An unparsable line is an error naming its line number, never a silent skip. A torn last line (no newline: a write
/// cut short, never committed) is ignored with a warning; the next append moves it aside (D04).
pub fn read_registry(corpus_dir: &Path) -> Result<Vec<(Value, String)>> {
    let path = corpus_dir.join("registry_log.jsonl");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = tks_registry::log::read_text(&path)?;
    let body = tks_registry::log::complete_lines(&text);
    let mut out = Vec::new();
    for (i, line) in body.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let ev: Value = tks_core::json::parse_str(line).map_err(|e| {
            Error::new(
                ErrorCode::InvalidRequest,
                format!("registry_log.jsonl line {}: {e}", i + 1),
            )
        })?;
        out.push((ev, line.to_string()));
    }
    if !text[body.len()..].trim().is_empty() {
        let n = body.lines().filter(|l| !l.trim().is_empty()).count() + 1;
        tks_registry::log::warn_skipped(&path, &[n], true);
    }
    Ok(out)
}
