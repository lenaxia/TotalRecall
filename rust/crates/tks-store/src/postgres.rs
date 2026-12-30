//! The PostgreSQL sketch (feature `postgres`).
//!
//! `PgStore` documents what a server-backed store must supply and **refuses to run** (`UNSUPPORTED_BACKEND`): the plan puts a
//! tested PostgreSQL implementation behind a CI service container (`docs/archive/RUST_PLAN.md` section 5, M5 exit criteria), and this repository
//! never ran one. Everything else of the [`Store`] trait is provided, so a real implementation is the ten primitives below plus
//! the DDL of `spec/ddl/postgres.sql`.
//!
//! What the implementation must do:
//!
//! * `query` / `execute`: rewrite each `?` placeholder to `$1, $2, ...` (statements never contain a literal `?`), bind JSON values
//!   as `NULL`, `BIGINT`, `DOUBLE PRECISION`, `TEXT`; return rows as [`Row`] with column names lower case.
//! * **Collation.** Create the database with `LC_COLLATE = 'C'`, or pass every statement through [`Dialect::text_ordered`] before it is
//!   sent (this stub's `query` / `execute` must), which appends `COLLATE "C"` to every text sort key of this crate: `ORDER BY` must be byte order (= code point order for UTF-8) like SQLite's BINARY collation, or
//!   two engines would order `Z` and `a`, or accented names, differently and the ids / dumps built from sorted rows would drift.
//! * **NULL order.** PostgreSQL sorts NULL last by default; every nullable sort key goes through [`Dialect::nulls_first`].
//! * `lower()` is Unicode aware on PostgreSQL and ASCII only on SQLite: `Store::resolve_entity` therefore compares `match_key`
//!   values for non-ASCII surfaces and the alias table gets a `(lower(alias))` index (docs/STATE.md).
//! * Transactions: `begin`, `commit`, `rollback` map to the driver's; nested calls join the outermost (as `SqliteStore` does).
//! * `has_table` / `columns` use `information_schema` (see [`Dialect::table_exists`], [`Dialect::columns_sql`]).
//! * Migrations: the same numbered list as `migrate`, recorded in `schema_version`; `SCHEMA_TOO_NEW` when the stored version is
//!   ahead; DDL differences are in `spec/ddl/postgres.sql` (`BIGINT`, `DOUBLE PRECISION`, no `AUTOINCREMENT`).

use crate::{Dialect, Result, Row, Store};
use serde_json::Value;
use tks_core::{Error, ErrorCode};

/// A PostgreSQL store that cannot be opened yet.
#[derive(Debug)]
pub struct PgStore {
    url_ref: String,
}

impl PgStore {
    /// `url_ref` names the connection (a secret reference, never the URL itself).
    pub fn open(url_ref: &str) -> Result<Self> {
        let _ = url_ref;
        Err(unsupported())
    }
}

fn unsupported() -> Error {
    Error::new(
        ErrorCode::UnsupportedBackend,
        "the PostgreSQL store is a sketch: see tks-store/src/postgres.rs",
    )
}

impl Store for PgStore {
    fn as_dyn(&self) -> &dyn Store {
        self
    }
    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }
    fn path(&self) -> &str {
        &self.url_ref
    }
    fn is_read_only(&self) -> bool {
        false
    }
    fn query(&self, sql: &str, _params: &[Value]) -> Result<Vec<Row>> {
        // what a real implementation sends: `?` -> `$n`, text sort keys collated byte-wise
        let _sent = Dialect::Postgres.text_ordered(sql);
        Err(unsupported())
    }
    fn execute(&self, _sql: &str, _params: &[Value]) -> Result<usize> {
        Err(unsupported())
    }
    fn execute_batch(&self, _sql: &str) -> Result<()> {
        Err(unsupported())
    }
    fn begin(&self) -> Result<()> {
        Err(unsupported())
    }
    fn commit(&self) -> Result<()> {
        Err(unsupported())
    }
    fn rollback(&self) -> Result<()> {
        Err(unsupported())
    }
}
