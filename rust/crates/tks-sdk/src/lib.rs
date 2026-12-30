//! `tks-sdk`: the Rust SDK of TKS Level 1.
//!
//! One trait, [`Api`] (`call(operation, &request) -> Result<result, TksError>`), with two implementations that behave the same:
//!
//! * [`Tks`]: the engine in this process, over a workspace directory. One store handle behind a mutex: calls from several threads run one at
//!   a time.
//! * [`Client`]: a `tks serve` server over HTTP (loopback, plain `http://`; a bearer token when the server wants one).
//!
//! The SDK adds no behaviour of its own: no retries that change semantics (a retry reuses its idempotency key), no prompt assembly, no model
//! calls (that is Level 2). Failures are [`TksError`], the spec `Error` object.
//!
//! # In process
//!
//! ```
//! use tks_sdk::{Api, ApiExt, CreateOptions, OpenOptions, Tks};
//! use tks_sdk::ops::WorkspaceCapabilitiesRequest;
//!
//! # let dir = std::env::temp_dir().join(format!("tks-sdk-doc-lib-{}", std::process::id()));
//! # let _ = std::fs::remove_dir_all(&dir);
//! // create a workspace (workspace.json, corpus/, out/tks.db) and open it
//! let tks = Tks::create(&dir, &CreateOptions::default(), &OpenOptions::default())?;
//!
//! // typed: one request type per operation, one result type
//! let caps = tks.run(&WorkspaceCapabilitiesRequest::default())?;
//! assert_eq!(caps.spec_version, "1.0.0-draft.1");
//!
//! // untyped: an operation name and a JSON object (what HTTP and MCP carry)
//! let answer = tks.call("facts.ask", &serde_json::json!({"subject": "nobody", "predicate": "owns"}))?;
//! assert_eq!(answer["status"], "NO_EVIDENCE");
//!
//! // errors are values of the spec error type: a missing required key is INVALID_REQUEST (HTTP 400)
//! let err = tks.call("facts.ask", &serde_json::json!({"subject": "x"})).unwrap_err();
//! assert_eq!((err.code.as_str(), err.status(), err.retryable), ("INVALID_REQUEST", 400, false));
//! # drop(tks); let _ = std::fs::remove_dir_all(&dir);
//! # Ok::<(), tks_sdk::TksError>(())
//! ```
//!
//! # Over HTTP
//!
//! The same calls against a running `tks serve --workspace DIR` (see `rust/README.md`):
//!
//! ```no_run
//! use tks_sdk::{ApiExt, Client};
//! use tks_sdk::ops::WorkspaceStatsRequest;
//!
//! let client = Client::new("http://127.0.0.1:8765")?.with_token(std::env::var("TKS_HTTP_TOKEN").unwrap_or_default());
//! let stats = client.run(&WorkspaceStatsRequest::default())?;
//! println!("{} facts, {} entities", stats.facts, stats.entities);
//! # Ok::<(), tks_sdk::TksError>(())
//! ```
//!
//! # Writing calls
//!
//! A request that writes carries an `idempotency_key` (8..128 characters of `[A-Za-z0-9._:-]`). Sending the same key with the same request again
//! returns the stored result with `receipt.replayed = true` and has no effect; the same key with another request is `IDEMPOTENCY_MISMATCH`.
//! After a [`TRANSPORT`] failure retry with the SAME key.

mod api;
mod client;
mod clock;
mod error;
mod hook;
mod local;
pub mod ops;

pub use api::{Api, ApiExt, Request};
pub use client::Client;
pub use clock::FileClock;
pub use error::{TRANSPORT, TksError};
pub use hook::install as install_ingest_hook;
pub use local::{CreateOptions, OpenOptions, Tks};
pub use ops::Ops;

/// Free the read state this thread replaced (`tks_engine::read::collect_garbage`); the servers call it after each response is written,
/// on the thread that served it (the state is thread-local).
pub fn collect_garbage() {
    tks_engine::read::collect_garbage();
}
