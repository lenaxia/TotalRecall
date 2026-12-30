//! The commitment read model (QC-2): every row of `commitments` in `rec_id` order as typed cells over one text buffer, instead of
//! 20k JSON maps. Readers filter, count and order on the cells and build the map of a row ([`Commitments::row`], exactly the row
//! `SELECT *` returns) only for the rows they show or hand to a hook that takes a map.
//!
//! The table is kept per process while the commitments table is unchanged (its change counter), and on disk in the read-cache
//! directory for the next process (`rs-<version>/commitments.rs.bin`, MV-1; keyed by the counter and the binary; without the counters by the database
//! files, as [`crate::read::persisted`]). It is never read from or written to disk inside a unit of work.

use serde_json::{Number, Value};
use std::cell::OnceCell;
use tks_store::{Result, Row, Store};

/// A stored value, as `Store::query` reads it: NULL, an integer, a real, or text (a range of the table's text buffer; a BLOB is its
/// hex text, as the store shows it).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Cell {
    Null,
    Int(i64),
    Real(f64),
    Text(u32, u32),
}

/// The columns the readers filter on, by position in the table (`None`: the table has no such column).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Col {
    RecId,
    Kind,
    Text,
    Quote,
    Status,
    SourceDoc,
    DocId,
    ObservedAt,
    OwnerSurface,
    OwnerEntityId,
    SubjectSurface,
    SubjectEntityId,
    ProjectEntityId,
    StatedBy,
    StatedAt,
    Due,
    DueEnd,
    Flags,
}

const COLS: [(Col, &str); 18] = [
    (Col::RecId, "rec_id"),
    (Col::Kind, "kind"),
    (Col::Text, "text"),
    (Col::Quote, "quote"),
    (Col::Status, "status"),
    (Col::SourceDoc, "source_doc"),
    (Col::DocId, "doc_id"),
    (Col::ObservedAt, "observed_at"),
    (Col::OwnerSurface, "owner_surface"),
    (Col::OwnerEntityId, "owner_entity_id"),
    (Col::SubjectSurface, "subject_surface"),
    (Col::SubjectEntityId, "subject_entity_id"),
    (Col::ProjectEntityId, "project_entity_id"),
    (Col::StatedBy, "stated_by"),
    (Col::StatedAt, "stated_at"),
    (Col::Due, "due"),
    (Col::DueEnd, "due_end"),
    (Col::Flags, "flags"),
];

/// Every commitment row, typed (see the module docs).
pub struct Commitments {
    names: Vec<String>,
    text: String,
    /// the cells, [`CELL_BYTES`] each, row-major (read in place: nothing is decoded until a cell is read)
    cells: Vec<u8>,
    n: usize,
    pos: [Option<usize>; COLS.len()],
    maps: Vec<OnceCell<Row>>,
}

impl std::fmt::Debug for Commitments {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Commitments")
            .field("rows", &self.n)
            .field("columns", &self.names)
            .finish_non_exhaustive()
    }
}

/// Bytes of one cell on disk: a tag and 8 bytes (an integer, a real's bits, or the text range).
const CELL_BYTES: usize = 9;

impl Commitments {
    fn with(names: Vec<String>, text: String, cells: Vec<u8>) -> Self {
        let n = if names.is_empty() {
            0
        } else {
            cells.len() / CELL_BYTES / names.len()
        };
        let mut pos = [None; COLS.len()];
        for (k, (_, name)) in COLS.iter().enumerate() {
            pos[k] = names.iter().position(|x| x == name);
        }
        Self {
            maps: (0..n).map(|_| OnceCell::new()).collect(),
            names,
            text,
            cells,
            n,
            pos,
        }
    }

    /// The table of rows in `rec_id` order, as [`crate::read::commitments_by_rec_id`] returns them.
    #[must_use]
    pub fn from_rows(rows: &[Row]) -> Self {
        let names: Vec<String> = rows
            .first()
            .map(|r| r.keys().cloned().collect())
            .unwrap_or_default();
        let mut text = String::new();
        let mut cells = Vec::with_capacity(rows.len() * names.len() * CELL_BYTES);
        for r in rows {
            for name in &names {
                put_cell(
                    &mut cells,
                    match r.get(name) {
                        Some(Value::Number(x)) => x
                            .as_i64()
                            .map_or_else(|| Cell::Real(x.as_f64().unwrap_or(0.0)), Cell::Int),
                        Some(Value::String(s)) => {
                            let at = u32::try_from(text.len()).unwrap_or(u32::MAX);
                            text.push_str(s);
                            Cell::Text(at, u32::try_from(s.len()).unwrap_or(u32::MAX))
                        }
                        _ => Cell::Null,
                    },
                );
            }
        }
        Self::with(names, text, cells)
    }

    /// The number of rows.
    #[must_use]
    pub fn len(&self) -> usize {
        self.n
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    fn cell(&self, i: usize, c: Col) -> Cell {
        // `COLS` lists the columns in the order of `Col`
        self.pos[c as usize].map_or(Cell::Null, |k| self.cell_at(i * self.names.len() + k))
    }

    fn cell_at(&self, j: usize) -> Cell {
        let b = &self.cells[j * CELL_BYTES..(j + 1) * CELL_BYTES];
        let x = u64::from_le_bytes([b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8]]);
        match b[0] {
            1 => Cell::Int(i64::from_ne_bytes(x.to_ne_bytes())),
            2 => Cell::Real(f64::from_bits(x)),
            3 => Cell::Text(
                u32::try_from(x >> 32).unwrap_or(0),
                u32::try_from(x & 0xffff_ffff).unwrap_or(0),
            ),
            _ => Cell::Null,
        }
    }

    fn cell_text(&self, cell: Cell) -> Option<&str> {
        match cell {
            Cell::Text(at, len) => self.text.get(at as usize..at as usize + len as usize),
            _ => None,
        }
    }

    /// `row_str(row, column)`: the column's text, `None` for NULL or a number.
    #[must_use]
    pub fn s(&self, i: usize, c: Col) -> Option<&str> {
        self.cell_text(self.cell(i, c))
    }

    /// The column's text when it is not empty (Python truthiness of a text column).
    #[must_use]
    pub fn t(&self, i: usize, c: Col) -> Option<&str> {
        self.s(i, c).filter(|x| !x.is_empty())
    }

    /// The row's `rec_id` (empty when NULL).
    #[must_use]
    pub fn rec_id(&self, i: usize) -> &str {
        self.s(i, Col::RecId).unwrap_or_default()
    }

    fn value(&self, cell: Cell) -> Value {
        match cell {
            Cell::Null => Value::Null,
            Cell::Int(x) => Value::from(x),
            Cell::Real(x) => Number::from_f64(x).map_or(Value::Null, Value::Number),
            Cell::Text(..) => Value::String(self.cell_text(cell).unwrap_or_default().to_string()),
        }
    }

    /// The row as `SELECT *` returns it (built at the first use, then kept).
    #[must_use]
    pub fn row(&self, i: usize) -> &Row {
        self.maps[i].get_or_init(|| {
            let w = self.names.len();
            let mut m = Row::with_capacity(w);
            for (k, name) in self.names.iter().enumerate() {
                m.insert(name.clone(), self.value(self.cell_at(i * w + k)));
            }
            m
        })
    }

    /// The cache file: a header (the key, the column names), the text, the cells.
    fn encode(&self, key: &str) -> Vec<u8> {
        let mut w = tks_search::bin::Writer::new();
        w.strs(&self.names);
        w.usize(self.n);
        let head = w.finish(key);
        tks_search::bin::Sections::build(&[&head, self.text.as_bytes(), &self.cells])
    }

    /// The table of a cache file written under `key`; `None` for another key or a file that does not check (every text cell must
    /// be a range of the text at character boundaries).
    fn decode(sec: &tks_search::bin::Sections, key: &str) -> Option<Self> {
        let head = sec.read_all(0)?;
        let mut r = tks_search::bin::Reader::open(&head, key)?;
        let names = r.strs()?;
        let n = r.usize()?;
        if !r.done() {
            return None;
        }
        let text = String::from_utf8(sec.read_all(1)?).ok()?;
        let cells = sec.read_all(2)?;
        if cells.len() != n.checked_mul(names.len())?.checked_mul(CELL_BYTES)? || (names.is_empty() && n != 0)
        {
            return None;
        }
        let t = Self::with(names, text, cells);
        for j in 0..t.n * t.names.len() {
            match t.cells[j * CELL_BYTES] {
                0..=2 => {}
                3 => {
                    if let Cell::Text(at, len) = t.cell_at(j) {
                        t.text.get(at as usize..at as usize + len as usize)?;
                    }
                }
                _ => return None,
            }
        }
        Some(t)
    }
}

fn put_cell(b: &mut Vec<u8>, c: Cell) {
    let (tag, x): (u8, u64) = match c {
        Cell::Null => (0, 0),
        Cell::Int(v) => (1, u64::from_ne_bytes(v.to_ne_bytes())),
        Cell::Real(v) => (2, v.to_bits()),
        Cell::Text(at, len) => (3, u64::from(at) << 32 | u64::from(len)),
    };
    b.push(tag);
    b.extend_from_slice(&x.to_le_bytes());
}

/// The table of `store`, read from the disk cache under `key` (the commitments table's change counter) when it is there, else from
/// the store (and then written there). `key` `None`: the database-file key of [`crate::read::persisted`]. Inside a unit of work it is
/// read from the store and nothing is written.
pub(crate) fn load(store: &dyn Store, key: Option<&str>) -> Result<Commitments> {
    let read = || -> Result<Commitments> {
        if !store.has_table("commitments")? {
            return Ok(Commitments::with(Vec::new(), String::new(), Vec::new()));
        }
        Ok(Commitments::from_rows(&crate::read::commitments_by_rec_id(
            store,
            "",
            &[],
        )?))
    };
    if store.in_write_unit() {
        return read();
    }
    let (Some(path), Some(k)) = (
        crate::read::cache_file(store, "commitments"),
        key.map(str::to_string)
            .or_else(|| crate::read::db_files_key(store)),
    ) else {
        return read();
    };
    let key = format!("commitments|{k}|{}", tks_search::bin::code_key());
    if let Some(t) = tks_search::bin::Sections::open(&path).and_then(|s| Commitments::decode(&s, &key)) {
        return Ok(t);
    }
    let t = read()?;
    tks_search::bin::write_file(&path, &t.encode(&key));
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rows_round_trip_as_stored() {
        let rows: Vec<Row> = [
            json!({"rec_id": "a", "kind": "action", "text": "x é", "due_confidence": 0.5, "n": 3, "flags": null}),
            json!({"rec_id": "b", "kind": "", "text": "", "due_confidence": null, "n": -1, "flags": "dup"}),
        ]
        .into_iter()
        .filter_map(|v| v.as_object().cloned())
        .collect();
        let t = Commitments::from_rows(&rows);
        let dir = std::env::temp_dir().join(format!("tks-ctable-{}", std::process::id()));
        let path = dir.join("c.bin");
        tks_search::bin::write_file(&path, &t.encode("k"));
        let sec = tks_search::bin::Sections::open(&path).expect("open");
        assert!(Commitments::decode(&sec, "other").is_none());
        let d = Commitments::decode(&sec, "k").expect("decode");
        let _ = std::fs::remove_dir_all(&dir);
        for (i, want) in rows.iter().enumerate() {
            assert_eq!(d.row(i), want);
            assert_eq!(
                serde_json::to_string(d.row(i)).ok(),
                serde_json::to_string(want).ok()
            );
        }
        assert_eq!(d.s(0, Col::Text), Some("x é"));
        assert_eq!(d.t(1, Col::Kind), None);
        assert_eq!(d.s(1, Col::Kind), Some(""));
        assert_eq!(d.s(0, Col::Flags), None);
        assert_eq!(d.s(0, Col::ProjectEntityId), None);
        assert_eq!(d.rec_id(1), "b");
    }
}
