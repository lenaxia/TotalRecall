//! `tks-http`: the loopback HTTP RPC server of TKS Level 1 (`POST /v1/<group>.<verb>`, `docs/INTERFACE.md` section 6,
//! `spec/openapi.yaml`). The reference is `tks/http_server.py`.
//!
//! The server is transport only: it serves any [`tks_sdk::Api`]. [`Owner`] puts a backend on its own thread (the way to serve one SQLite
//! store: all calls queue to that thread, in arrival order, with a per-call deadline).
//!
//! Behaviour, in the order a request meets it:
//! 1. `GET /healthz` answers `{"ok":true}` without authentication. Any other method is `INVALID_REQUEST` (400): every operation is a POST.
//! 2. A peer that is not loopback is `UNAUTHENTICATED` unless `allow_non_loopback` is set; a missing or wrong `Authorization: Bearer`
//!    token is `UNAUTHENTICATED` (constant-time comparison, the token is never echoed or logged); `RATE_LIMITED` past the per-minute
//!    limit (off by default); a path outside `/v1/` is `NOT_FOUND`.
//! 3. The body: `Content-Length` required when there is a body (chunked is refused), at most 2 MiB (`TOO_LARGE` 413; the rest of the body
//!    is read and dropped so the client can read the answer), `Content-Type` JSON when present, UTF-8 JSON (`JSON_PARSE` 422); an
//!    empty body is `{}`.
//! 4. The operation runs on the backend. Success is 200 with the result object; a failure is the spec `Error` object with the status of
//!    `spec/errors.json`, plus `Retry-After` when the error carries one. A result over 4 MiB is `TOO_LARGE`.
//!
//! Every response carries `Cache-Control: no-store` and no CORS header. Beyond loopback the server refuses to start without BOTH
//! `allow_non_loopback` and a token. There is no TLS: terminate it in front of the server.
//!
//! ```
//! use std::sync::Arc;
//! use tks_http::{Config, Owner, Server};
//! use tks_sdk::{Api, Client, CreateOptions, OpenOptions, Tks};
//!
//! # let dir = std::env::temp_dir().join(format!("tks-http-doc-{}", std::process::id()));
//! # let _ = std::fs::remove_dir_all(&dir);
//! Tks::create(&dir, &CreateOptions::default(), &OpenOptions::default())?;
//! // the workspace is opened on its own thread; the server serves that thread
//! let root = dir.clone();
//! let owner = Arc::new(Owner::spawn(move || Tks::open(&root, &OpenOptions::default()), Some(std::time::Duration::from_secs(30)))?);
//! let server = Server::bind(Config { bind: "127.0.0.1:0".parse().unwrap(), ..Config::default() }, owner.clone())
//!     .map_err(|e| tks_sdk::TksError::transport(e.to_string()))?;
//! let (url, stop) = (server.url(), server.shutdown_handle());
//! let thread = std::thread::spawn(move || server.run());
//!
//! let stats = Client::new(&url)?.call("workspace.stats", &serde_json::json!({}))?;
//! assert_eq!(stats["facts"], 0);
//!
//! stop.shutdown();
//! assert_eq!(thread.join().unwrap(), 0, "no connection left open");
//! owner.close();
//! # let _ = std::fs::remove_dir_all(&dir);
//! # Ok::<(), tks_sdk::TksError>(())
//! ```

mod owner;
pub mod rules;
mod server;
mod wire;

pub use owner::Owner;
pub use server::{
    Config, MAX_REQUEST_BYTES, MAX_RESPONSE_BYTES, Server, ShutdownHandle, StartError, is_loopback,
};
