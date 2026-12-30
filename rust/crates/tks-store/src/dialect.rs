//! The engine seam: the ONLY place engine-specific SQL text lives (`tks/dialect.py`).
//!
//! Application SQL in this crate is written with `?` placeholders and the helpers below. `PgStore` rewrites `?` to `$n` before it
//! sends a statement. The PostgreSQL forms are generated and unit-tested as strings, never executed against a server here.
//!
//! * `insert_ignore`: `INSERT ... ON CONFLICT DO NOTHING` (SQLite >= 3.24, PostgreSQL). It does NOT swallow NOT NULL or CHECK
//!   violations, unlike the old `INSERT OR IGNORE`.
//! * `upsert`: `INSERT ... ON CONFLICT (key) DO UPDATE SET c = excluded.c` (updates in place; unlisted columns keep their value).
//! * `ci_eq`: `lower(col) = lower(?)`. `lower()` folds ASCII only on SQLite and Unicode on PostgreSQL, so callers that must treat
//!   non-ASCII text identically compare `match_key` values in the application (see `Store::resolve_entity`).
//! * `nulls_first`: NULLs sort FIRST (the SQLite default; PostgreSQL's default is LAST), spelled out.
//! * `text_order`: PostgreSQL needs `col COLLATE "C"` on every text sort key so that `ORDER BY` is byte order (= code point order
//!   for UTF-8) like SQLite's BINARY collation. A deployment can create the database with `LC_COLLATE = 'C'` instead and treat
//!   this helper as a guard. Every `ORDER BY` of this crate on a text column goes through [`Dialect::order`] for that reason.
//! * `rowid` / `oid` are never used: every ordering is a real column (`docs/SQL_ORDER.md`).

/// The two engines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Sqlite,
    Postgres,
}

impl Dialect {
    /// The placeholder this engine's driver wants (`?` or `%s`); statements of this crate use `?` and `PgStore` rewrites them.
    #[must_use]
    pub const fn placeholder(self) -> &'static str {
        match self {
            Self::Sqlite => "?",
            Self::Postgres => "%s",
        }
    }

    #[must_use]
    pub fn ph(self, n: usize) -> String {
        vec![self.placeholder(); n].join(", ")
    }

    /// `INSERT INTO t (cols) VALUES (...) ON CONFLICT DO NOTHING`.
    #[must_use]
    pub fn insert_ignore(self, table: &str, cols: &[&str]) -> String {
        format!(
            "INSERT INTO {table} ({}) VALUES ({}) ON CONFLICT DO NOTHING",
            cols.join(", "),
            self.ph(cols.len())
        )
    }

    /// `INSERT ... ON CONFLICT (key) DO UPDATE SET ...` (`DO NOTHING` when every column is a key column).
    #[must_use]
    pub fn upsert(self, table: &str, cols: &[&str], key: &[&str]) -> String {
        let rest: Vec<String> = cols
            .iter()
            .filter(|c| !key.contains(c))
            .map(|c| format!("{c} = excluded.{c}"))
            .collect();
        let action = if rest.is_empty() {
            "DO NOTHING".to_string()
        } else {
            format!("DO UPDATE SET {}", rest.join(", "))
        };
        format!(
            "INSERT INTO {table} ({}) VALUES ({}) ON CONFLICT ({}) {action}",
            cols.join(", "),
            self.ph(cols.len()),
            key.join(", ")
        )
    }

    /// `lower(col) = lower(?)`.
    #[must_use]
    pub fn ci_eq(self, col: &str) -> String {
        format!("lower({col}) = lower({})", self.placeholder())
    }

    /// NULLs first, explicitly.
    #[must_use]
    pub fn nulls_first(self, col: &str) -> String {
        format!("CASE WHEN {col} IS NULL THEN 0 ELSE 1 END, {}", self.order(col))
    }

    /// A text sort key: `col COLLATE "C"` on PostgreSQL, `col` on SQLite.
    #[must_use]
    pub fn order(self, col: &str) -> String {
        match self {
            Self::Sqlite => col.to_string(),
            Self::Postgres => format!("{col} COLLATE \"C\""),
        }
    }

    /// Total order of `auto_decisions` rows, oldest first (D90): ids of the `d2-<8 digit sequence>-<hex>` scheme sort by their
    /// sequence (the registry-log line of the event), after every row of the older scheme, which sorts by `created_at`; the id
    /// breaks the remaining ties. The clock never decides between two rows of the new scheme.
    #[must_use]
    pub fn decision_order(self, desc: bool) -> String {
        let d = if desc { " DESC" } else { "" };
        let new = "substr(decision_id, 1, 3) = 'd2-'";
        let (c, id) = match self {
            Self::Sqlite => ("created_at".to_string(), "decision_id".to_string()),
            Self::Postgres => (
                "created_at COLLATE \"C\"".to_string(),
                "decision_id COLLATE \"C\"".to_string(),
            ),
        };
        format!(
            "CASE WHEN {new} THEN 1 ELSE 0 END{d}, CASE WHEN {new} THEN substr(decision_id, 4, 8) ELSE '' END{d}, {c}{d}, {id}{d}"
        )
    }

    /// An `ORDER BY` list of text columns (each through [`Dialect::order`]).
    #[must_use]
    pub fn order_by(self, cols: &[&str]) -> String {
        cols.iter().map(|c| self.order(c)).collect::<Vec<_>>().join(", ")
    }

    /// The statement as this engine must see it with respect to text ordering: on PostgreSQL every plain column of the LAST `ORDER BY`
    /// list gets `COLLATE "C"` (a `CASE` expression and an item that already names a collation are left alone, `DESC` / `ASC` stay
    /// last); on SQLite the statement is unchanged. Every `ORDER BY` of this crate sorts on text columns only (ids, surfaces,
    /// timestamps and dates as text), so the rewrite is safe for them; a numeric sort key would need its own handling.
    #[must_use]
    pub fn text_ordered(self, sql: &str) -> String {
        if self == Self::Sqlite {
            return sql.to_string();
        }
        let Some(at) = sql.rfind("ORDER BY ") else {
            return sql.to_string();
        };
        let (head, tail) = sql.split_at(at + "ORDER BY ".len());
        let (list, rest) = tail.find(" LIMIT ").map_or((tail, ""), |i| tail.split_at(i));
        let items: Vec<String> = list
            .split(',')
            .map(|item| {
                let t = item.trim();
                if t.contains("CASE") || t.contains("END") || t.contains("COLLATE") || t.contains('(') {
                    return t.to_string();
                }
                let (col, dir) = t.strip_suffix(" DESC").map_or_else(
                    || t.strip_suffix(" ASC").map_or((t, ""), |c| (c, " ASC")),
                    |c| (c, " DESC"),
                );
                format!("{col} COLLATE \"C\"{dir}")
            })
            .collect();
        format!("{head}{}{rest}", items.join(", "))
    }

    /// Case-sensitive prefix test without `LIKE` (`LIKE` is case-insensitive on SQLite and not on PostgreSQL).
    #[must_use]
    pub fn starts_with(self, col: &str, prefix: &str) -> String {
        let lit = prefix.replace('\'', "''");
        format!("substr({col}, 1, {}) = '{lit}'", prefix.chars().count())
    }

    /// `(sql, params)`: one row when the table exists.
    #[must_use]
    pub fn table_exists(self) -> &'static str {
        match self {
            Self::Sqlite => "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?",
            Self::Postgres => "SELECT 1 FROM information_schema.tables WHERE table_name = ?",
        }
    }

    /// `(sql, uses_pragma)`: rows with a `name` column, one per column of `table`.
    #[must_use]
    pub fn columns_sql(self, table: &str) -> String {
        match self {
            Self::Sqlite => format!("PRAGMA table_info({table})"),
            Self::Postgres => format!(
                "SELECT column_name AS name FROM information_schema.columns WHERE table_name = '{}'",
                table.replace('\'', "''")
            ),
        }
    }
}
