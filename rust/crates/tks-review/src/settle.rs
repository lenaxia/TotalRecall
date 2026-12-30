//! `tks.backlog.settle`: the definition rules over every group (`tks.autopromote`, `full`) then the backlog rules, repeated until
//! a round decides and flags nothing: the state a rebuild of the workspace reaches.

use crate::Result;
use serde_json::{Value, json};
use tks_core::{Error, ErrorCode};
use tks_store::Store;
use tks_workspace::Workspace;

/// One round of [`settle`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Round {
    pub round: usize,
    pub applied: usize,
    pub reevaluated: usize,
    pub candidates: usize,
    pub backlog: usize,
}

impl Round {
    #[must_use]
    pub fn to_value(&self) -> Value {
        json!({"round": self.round, "applied": self.applied, "reevaluated": self.reevaluated, "candidates": self.candidates,
               "backlog": self.backlog})
    }
}

/// The backlog rules of one round (`tks.backlog.run`): the number of groups decided.
pub fn backlog_run(store: &dyn Store, ws: &Workspace) -> Result<usize> {
    Ok(crate::backlog::run(store, ws, None, None)?.applied.len())
}

/// Definition rules + backlog rules to a fixpoint (at most `max_rounds`).
pub fn settle(store: &dyn Store, ws: &Workspace, max_rounds: usize) -> Result<Vec<Round>> {
    let docs = tks_autopromote::run::docs_from_manifest(ws, None);
    let mut rounds = Vec::new();
    for i in 0..max_rounds {
        let o = tks_autopromote::model::RunOpts {
            docs: docs.clone(),
            only_docs: None,
            dry_run: false,
            alias_threshold: None,
            new_threshold: None,
            min_confidence: None,
            full: true,
            log_dir: None,
            quiet: true,
        };
        let rep = if ws.policies.auto_promotion.enabled {
            Some(tks_autopromote::run::run(store, ws, &o, &mut std::io::sink())?)
        } else {
            None
        };
        let bl = backlog_run(store, ws)?;
        let r = Round {
            round: i + 1,
            applied: rep.as_ref().map_or(0, |r| r.applied.len()),
            reevaluated: rep.as_ref().map_or(0, |r| r.reevaluated.len()),
            candidates: rep.as_ref().map_or(0, |r| r.candidates.len()),
            backlog: bl,
        };
        let done = r.applied == 0 && r.reevaluated == 0 && r.backlog == 0;
        rounds.push(r);
        if done {
            return Ok(rounds);
        }
    }
    Err(Error::new(
        ErrorCode::Internal,
        format!("automatic decisions did not reach a fixpoint in {max_rounds} rounds"),
    ))
}
