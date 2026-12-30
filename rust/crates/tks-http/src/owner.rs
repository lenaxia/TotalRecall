//! The single owner thread of a store.
//!
//! SQLite handles are used from one thread: [`Owner`] builds the backend INSIDE a dedicated thread (so the connection belongs to it) and
//! serialises every call through a queue, in arrival order. It is an [`Api`] itself, so the server and the MCP loop can share it from
//! any number of threads. Differences from a bare mutex: a per-call deadline (a call waiting longer than the deadline gets `INTERNAL`,
//! retryable, and is skipped when still queued; one that already started runs to completion and a retry with the same idempotency
//! key replays its result), and a panic in a call is caught and reported as `INTERNAL` without ending the thread.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use tks_core::ErrorCode;
use tks_sdk::{Api, TksError};

const QUEUED: u8 = 0;
const RUNNING: u8 = 1;
const ABANDONED: u8 = 2;

struct Job {
    operation: String,
    request: serde_json::Value,
    state: Arc<AtomicU8>,
    reply: Sender<Result<serde_json::Value, TksError>>,
}

/// A backend on its own thread. Dropping it stops the thread after the running call and drops the backend (closing the store).
#[derive(Debug)]
pub struct Owner {
    tx: Mutex<Option<Sender<Job>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
    call_timeout: Option<Duration>,
}

impl Owner {
    /// Run `factory` on a new thread and keep its backend there. `call_timeout`: the longest a call may wait for its answer (the spec
    /// says 30 s; `None` = no limit). A failing factory is returned here.
    pub fn spawn<A, F>(factory: F, call_timeout: Option<Duration>) -> Result<Self, TksError>
    where
        A: Api + 'static,
        F: FnOnce() -> Result<A, TksError> + Send + 'static,
    {
        let (tx, rx) = mpsc::channel::<Job>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), TksError>>();
        let thread = std::thread::Builder::new()
            .name("tks-owner".into())
            .spawn(move || {
                let backend = match factory() {
                    Ok(b) => {
                        let _ = ready_tx.send(Ok(()));
                        b
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                while let Ok(job) = rx.recv() {
                    if job
                        .state
                        .compare_exchange(QUEUED, RUNNING, Ordering::SeqCst, Ordering::SeqCst)
                        .is_err()
                    {
                        continue; // abandoned while queued: the caller already got its error
                    }
                    let out = catch_unwind(AssertUnwindSafe(|| backend.call(&job.operation, &job.request)))
                        .unwrap_or_else(|_| Err(TksError::new(ErrorCode::Internal, "unexpected panic")));
                    let _ = job.reply.send(out);
                    // on the owner thread, after the answer is handed over: the read state the call replaced is freed off the request path
                    tks_sdk::collect_garbage();
                }
            })
            .map_err(|e| {
                TksError::new(
                    ErrorCode::Internal,
                    format!("cannot start the owner thread: {}", e.kind()),
                )
            })?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                tx: Mutex::new(Some(tx)),
                thread: Mutex::new(Some(thread)),
                call_timeout,
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => Err(TksError::new(
                ErrorCode::Internal,
                "the owner thread ended while opening the workspace",
            )),
        }
    }

    /// Stop the thread (after the call it is running) and wait for it; the backend is dropped on that thread.
    pub fn close(&self) {
        if let Ok(mut tx) = self.tx.lock() {
            tx.take();
        }
        if let Some(t) = self.thread.lock().ok().and_then(|mut t| t.take()) {
            let _ = t.join();
        }
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        self.close();
    }
}

impl Api for Owner {
    fn call(&self, operation: &str, request: &serde_json::Value) -> Result<serde_json::Value, TksError> {
        let (reply, answer) = mpsc::channel();
        let state = Arc::new(AtomicU8::new(QUEUED));
        let job = Job {
            operation: operation.to_string(),
            request: request.clone(),
            state: Arc::clone(&state),
            reply,
        };
        {
            let guard = self
                .tx
                .lock()
                .map_err(|_| TksError::new(ErrorCode::Internal, "the owner thread is gone"))?;
            let tx = guard
                .as_ref()
                .ok_or_else(|| TksError::new(ErrorCode::Internal, "the server is shutting down"))?;
            tx.send(job)
                .map_err(|_| TksError::new(ErrorCode::Internal, "the owner thread is gone"))?;
        }
        let got = match self.call_timeout {
            Some(t) => answer.recv_timeout(t),
            None => answer.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match got {
            Ok(r) => r,
            Err(RecvTimeoutError::Timeout) => {
                // still queued: skip it; already running: it finishes, a retry with the same key replays
                let _ = state.compare_exchange(QUEUED, ABANDONED, Ordering::SeqCst, Ordering::SeqCst);
                let mut e = TksError::new(
                    ErrorCode::Internal,
                    "the call did not finish within the call timeout; retry with the same idempotency key",
                );
                e.retry_after_seconds = Some(1);
                Err(e)
            }
            Err(RecvTimeoutError::Disconnected) => {
                Err(TksError::new(ErrorCode::Internal, "the owner thread is gone"))
            }
        }
    }
}
