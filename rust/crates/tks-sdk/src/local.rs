//! The in-process facade: [`Tks`] opens a workspace directory and runs the Level-1 operations on this process's engine.
//!
//! Semantics. One `Tks` owns ONE store handle behind a mutex: calls from several threads run one at a time, in the order they get the
//! lock, and each call is a complete operation (the engine commits per public operation). A panic inside an operation is caught,
//! reported as `INTERNAL` (the class only, never the text) and does not poison the handle; the store's transaction is rolled back
//! when its guard unwinds. Two `Tks` on the same workspace directory in one process share nothing but the file: SQLite serialises
//! their writes: the second writer waits at the start of its unit of work (the busy timeout, 5 s; D05) and sees `WORKSPACE_LOCKED`
//! only past it.

use crate::api::Api;
use crate::error::TksError;
use serde_json::Value;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{Arc, Mutex};
use tks_core::ErrorCode;
use tks_l1::Dispatcher;
use tks_tasks::PassConfig;
use tks_workspace::{Clock, Workspace, WorkspacePolicies};

/// How to open a workspace.
#[derive(Debug, Clone)]
pub struct OpenOptions {
    /// open the database read-only: every mutating operation fails with `READ_ONLY`
    pub read_only: bool,
    /// time source (default: the wall clock); tests and fixtures pass a settable or file clock
    pub clock: Option<Arc<dyn Clock>>,
    /// chunk sizes and the relations step of the work-item operations (default: [`PassConfig::default`]; the command line builds
    /// it from `TKS_PASSES_*` and `--passes-config`)
    pub passes: PassConfig,
    /// a mutating operation without `idempotency_key` is `INVALID_REQUEST` (default `true`)
    pub require_keys: bool,
}

impl Default for OpenOptions {
    fn default() -> Self {
        Self {
            read_only: false,
            clock: None,
            passes: PassConfig::default(),
            require_keys: true,
        }
    }
}

/// How to create a workspace.
#[derive(Debug, Clone, Default)]
pub struct CreateOptions {
    /// the workspace name (default: the directory name)
    pub name: Option<String>,
    /// a `seed.json` object `{group: {entity_id: {type, name, aliases}}}`, written when the file does not exist
    pub seed: Option<Value>,
    /// policies written to the manifest (default: [`WorkspacePolicies::default`])
    pub policies: Option<WorkspacePolicies>,
}

/// One open workspace, in process. See the module documentation for the threading semantics.
#[derive(Debug)]
pub struct Tks {
    inner: Mutex<Dispatcher>,
}

impl Tks {
    /// Open the workspace at `root` (a directory with `workspace.json`).
    pub fn open(root: impl AsRef<Path>, options: &OpenOptions) -> Result<Self, TksError> {
        crate::hook::install();
        let ws = Workspace::open(root.as_ref(), options.read_only, options.clock.clone())?;
        let tks = tks_engine::facade::Tks::open(ws, options.read_only)?;
        Ok(Self::from_dispatcher(Dispatcher::new(
            tks,
            options.passes.clone(),
            options.require_keys,
        )))
    }

    /// Create the workspace at `root` (`workspace.json`, `corpus/`, `out/`) and open it. Fails with `WORKSPACE_EXISTS` when
    /// `root` already holds one.
    pub fn create(
        root: impl AsRef<Path>,
        create: &CreateOptions,
        options: &OpenOptions,
    ) -> Result<Self, TksError> {
        Workspace::create(
            root.as_ref(),
            create.name.as_deref(),
            create.policies.clone(),
            options.clock.clone(),
            false,
            create.seed.as_ref(),
        )?;
        Self::open(root, options)
    }

    /// Wrap a dispatcher you built yourself (a store you opened with other policies, a scenario harness).
    #[must_use]
    pub fn from_dispatcher(dispatcher: Dispatcher) -> Self {
        crate::hook::install();
        Self {
            inner: Mutex::new(dispatcher),
        }
    }

    /// Run `f` with the dispatcher (serialised with every other call). For tools that need the engine facade itself.
    pub fn with_dispatcher<R>(&self, f: impl FnOnce(&mut Dispatcher) -> R) -> Result<R, TksError> {
        let mut guard = self.inner.lock().map_err(|_| {
            TksError::new(
                ErrorCode::Internal,
                "the workspace handle is poisoned; restart the process",
            )
        })?;
        catch_unwind(AssertUnwindSafe(|| f(&mut guard)))
            .map_err(|_| TksError::new(ErrorCode::Internal, "unexpected panic"))
    }
}

impl Api for Tks {
    fn call(&self, operation: &str, request: &Value) -> Result<Value, TksError> {
        self.with_dispatcher(|d| d.call(operation, request))?
            .map_err(TksError::from)
    }
}
