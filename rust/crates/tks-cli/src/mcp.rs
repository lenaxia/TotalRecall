//! `tks mcp`: the MCP server over stdio (`python3 -m tks.mcp_server`).

use crate::flags::Flags;
use crate::serve::{WORKSPACE_SWITCHES, WORKSPACE_VALUED, open_workspace};
use std::io::Write;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::OnceLock;
use tks_mcp::{CATALOGUES, McpServer};
use tks_sdk::{Api, Tks, TksError};

/// The workspace, opened at the first tool call: `initialize`, `ping` and `tools/list` answer before the database is touched.
///
/// RX-14: a read operation is served by a READ-ONLY open of the workspace until the session's first writing operation (`OPS`
/// `mutating`), which opens it for writing; from then on every operation uses the writer, so the session reads its own writes. A
/// read-write SQLite connection switches the file to WAL mode and checkpoints the WAL when it closes, so before this a session of
/// read tools rewrote `tks.db` (its mtime, and its header when it was not in WAL mode yet) although no row changed. When the read-only
/// open fails (no database yet, or one that needs a migration) the writer serves the reads, as before.
struct Lazy {
    f: Flags,
    ro: OnceLock<Result<Tks, String>>,
    rw: OnceLock<Result<Tks, String>>,
}

/// Does `operation` only read? Unknown names count as writes (the writer is the safe side); the recall sources read.
fn reads_only(operation: &str) -> bool {
    tks_recall::is_read_source(operation)
        || tks_l1::OPS
            .iter()
            .find(|o| o.name == operation)
            .is_some_and(|o| !o.mutating)
}

impl Lazy {
    fn writer(&self) -> &Result<Tks, String> {
        self.rw.get_or_init(|| open_workspace(&self.f, false))
    }

    fn reader(&self) -> &Result<Tks, String> {
        let ro = self.ro.get_or_init(|| {
            let mut options = crate::serve::open_options(&self.f)?;
            options.read_only = true;
            let root = self.f.value("workspace").ok_or("--workspace DIR is required")?;
            Tks::open(root, &options).map_err(|e| format!("cannot open the workspace {root}: {e}"))
        });
        if ro.is_ok() { ro } else { self.writer() }
    }

    fn for_op(&self, operation: &str) -> &Result<Tks, String> {
        let read_only_session = self.f.switch("read-only") || self.f.switch("readonly");
        if read_only_session {
            return self.writer(); // opened read-only by its flags
        }
        if reads_only(operation) && self.rw.get().is_none() {
            self.reader()
        } else {
            self.writer()
        }
    }
}

impl Api for Lazy {
    fn call(&self, operation: &str, request: &serde_json::Value) -> Result<serde_json::Value, TksError> {
        match self.for_op(operation) {
            // RC-7: the term rows a recall reads beside the dispatcher's operations
            Ok(t) => tks_recall::Backed(t).call(operation, request),
            Err(m) => Err(TksError::new(tks_core::ErrorCode::Internal, m.clone())),
        }
    }
}

pub(crate) const USAGE: &str =
    "usage: tks mcp --workspace DIR [--read-only|--readonly] [--tools daily|owner|full|spec|legacy|all]
                [--passes-config JSON] [--no-require-keys] [--host-lock FILE (or env TKS_HOST_LOCK)] [--clock-file FILE]";

pub fn run(args: &[String]) -> ExitCode {
    let r = (|| -> Result<(), String> {
        let mut valued = vec!["tools"];
        valued.extend_from_slice(WORKSPACE_VALUED);
        let mut switches = vec!["readonly"];
        switches.extend_from_slice(WORKSPACE_SWITCHES);
        // `tks.mcp_server.main` ignores the arguments it does not know (`--help` included); CH-1 refuses them (guard.rs) and
        // answers -h / --help before this runs
        let f = Flags::parse(args, &valued, &switches).map_err(|e| format!("{e}\n{USAGE}"))?;
        let which = f.value("tools").unwrap_or("daily").to_string();
        if !CATALOGUES.contains(&which.as_str()) {
            return Err(tks_mcp::unknown_catalogue(&which));
        }
        // without --workspace the first tool call answers that it is required (the reference opens its default workspace then)
        if let Some(root) = f.value("workspace")
            && !std::path::Path::new(root).join("workspace.json").is_file()
        {
            return Err(format!("cannot open the workspace {root}: no workspace.json"));
        }
        // lock-fix: a writable session holds the workspace's single-writer lock for its life (see `serve::writer_lock`); a second
        // writer exits at once with WORKSPACE_LOCKED. `--read-only` takes none.
        let read_only = f.switch("read-only") || f.switch("readonly");
        let _writer = match f.value("workspace") {
            Some(root) => crate::serve::writer_locks(&f, root, read_only, "tks mcp")?,
            None => (None, None),
        };
        let lazy = Lazy {
            f,
            ro: OnceLock::new(),
            rw: OnceLock::new(),
        };
        let server =
            McpServer::new(Arc::new(lazy), &which).ok_or_else(|| tks_mcp::unknown_catalogue(&which))?;
        let server = server.with_renderers(crate::render_hooks());
        let stdin = std::io::stdin();
        let stdout = std::io::stdout();
        let mut out = stdout.lock();
        server
            .serve(stdin.lock(), &mut out)
            .map_err(|e| format!("stdio: {}", e.kind()))?;
        let _ = out.flush();
        Ok(())
    })();
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(m) => {
            eprintln!("error: {m}");
            ExitCode::from(2)
        }
    }
}
