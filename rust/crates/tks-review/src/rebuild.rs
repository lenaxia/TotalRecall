//! The workspace rebuild (`tools/build_live_workspace.build_db`; `PORT_PLAN` section 3): seed (glossary + registry log), term
//! evidence from the passes state, extract apply, commitments apply, `reconcile_and_apply` for the documents whose passes were
//! never reconciled (or changed), then [`crate::settle::settle`]. `again`: one more reconcile + settle on the existing database,
//! which must change nothing.

use crate::Result;
use crate::reconcile::{Reconciled, reconcile_and_apply, sync_term_evidence};
use crate::settle::{Round, settle};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use tks_core::{Error, ErrorCode};
use tks_store::{Store, row_i64};
use tks_workspace::{SettableClock, Workspace};

/// What one rebuild did.
#[derive(Debug, Clone)]
pub struct Report {
    pub built_at: String,
    pub again: bool,
    pub counts: Value,
    pub term_evidence_rows: usize,
    pub reconciled: Reconciled,
    pub rounds: Vec<Round>,
}

impl Report {
    #[must_use]
    pub fn to_value(&self) -> Value {
        json!({"built_at": self.built_at, "again": self.again, "counts": self.counts, "term_evidence_rows": self.term_evidence_rows,
               "reconciled_documents": self.reconciled.reconciled, "unchanged_documents": self.reconciled.unchanged.len(),
               "replaced_staged": self.reconciled.replaced_staged.len(),
               "auto_rounds": self.rounds.iter().map(Round::to_value).collect::<Vec<_>>()})
    }
}

fn counts(store: &dyn Store) -> Result<Value> {
    let mut m = serde_json::Map::new();
    for t in [
        "documents",
        "facts",
        "staged_facts",
        "commitments",
        "entities",
        "auto_decisions",
    ] {
        let n = if store.has_table(t)? {
            store
                .query(&format!("SELECT COUNT(*) AS n FROM {t}"), &[])?
                .first()
                .and_then(|r| row_i64(r, "n"))
                .unwrap_or(0)
        } else {
            0
        };
        m.insert(t.into(), json!(n));
    }
    Ok(Value::Object(m))
}

/// Rebuild the database of the workspace at `root` from its files with the clock pinned to `built_at` (`--again`: on the existing
/// database). The ingest hook (auto-promotion after an apply) must be registered by the caller.
pub fn rebuild(root: &Path, built_at: &str, again: bool) -> Result<Report> {
    let epoch = tks_workspace::parse_iso(built_at).ok_or_else(|| {
        Error::new(
            ErrorCode::InvalidRequest,
            "--built-at must be YYYY-MM-DDTHH:MM:SSZ",
        )
    })?;
    let ws = Workspace::open(root, false, Some(Arc::new(SettableClock::at(epoch))))?;
    if ws.passes_base() != ws.corpus_out() {
        return Err(Error::new(
            ErrorCode::InvalidRequest,
            format!(
                "passes base {} differs from {}: a reconcile would write its batch files where `extract apply` does not read them",
                ws.passes_base().display(),
                ws.corpus_out().display()
            ),
        ));
    }
    if !again {
        for suffix in ["", "-wal", "-shm"] {
            let p = std::path::PathBuf::from(format!("{}{suffix}", ws.db_path.display()));
            if p.exists() {
                std::fs::remove_file(&p).map_err(|e| {
                    Error::new(
                        ErrorCode::Internal,
                        format!("remove {}: {}", p.display(), e.kind()),
                    )
                })?;
            }
        }
    }
    for sub in ["responses", "c_responses"] {
        std::fs::create_dir_all(ws.corpus_out().join(sub))
            .map_err(|e| Error::new(ErrorCode::Internal, format!("create batch dir: {}", e.kind())))?;
    }
    let store = ws.open_store_raw(false)?;
    tks_engine::seed::seed(&store, &ws.corpus_dir)?;
    let mut te = 0;
    if !again {
        te = sync_term_evidence(&ws, &store, None)?;
        tks_engine::extract::apply(&ws, &store)?;
        tks_engine::commitments::apply(&ws, &store)?;
    }
    let reconciled = reconcile_and_apply(&ws, &store, None, false)?;
    let rounds = settle(&store, &ws, 10)?;
    Ok(Report {
        built_at: built_at.to_string(),
        again,
        counts: counts(&store)?,
        term_evidence_rows: te,
        reconciled,
        rounds,
    })
}
