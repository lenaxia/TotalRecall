//! Types of the chunk plan and the parser's units. Field names are the keys of the reference's plan dictionaries.

use crate::layouts::LayoutHint;
use serde::Serialize;

/// Parser unit kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Heading,
    Meta,
    Prose,
    List,
    Quote,
    Table,
    Message,
}

/// A message of a thread: sequence number, author, timestamp text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Msg {
    pub n: usize,
    pub author: String,
    pub ts: Option<String>,
}

/// A data row of a table: 1-based number and offsets in the document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    pub n: usize,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone)]
pub struct Unit {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
    pub path: Vec<String>,
    pub level: usize,
    pub title: String,
    pub msg: Option<Msg>,
    pub continued: bool,
    pub rows: Option<Vec<Row>>,
    pub header_text: String,
    pub items: Option<Vec<usize>>,
    pub table_start: usize,
}

impl Unit {
    #[must_use]
    pub fn new(kind: Kind, start: usize, end: usize, path: Vec<String>) -> Self {
        Self {
            kind,
            start,
            end,
            path,
            level: 0,
            title: String::new(),
            msg: None,
            continued: false,
            rows: None,
            header_text: String::new(),
            items: None,
            table_start: 0,
        }
    }

    #[must_use]
    pub fn size(&self) -> usize {
        self.end - self.start
    }
}

/// One chunk of the plan (`text[start:end]`, plus the repeated header for table chunks).
#[derive(Debug, Clone, Serialize)]
pub struct Chunk {
    pub id: String,
    pub kind: String,
    pub start: usize,
    pub own_start: usize,
    pub end: usize,
    pub context_header: String,
    pub path: Vec<String>,
    pub messages: Vec<Msg>,
    pub header_text: String,
    pub header_repeat: bool,
    pub rows: Vec<Row>,
    pub table_rows_total: usize,
    pub lead_in: String,
    pub continued: bool,
    pub chars: usize,
    pub layout_hints: Vec<LayoutHint>,
    #[serde(skip)]
    pub(crate) units: Option<Vec<Unit>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Stats {
    pub chars: usize,
    pub units: usize,
    pub chunks: usize,
    pub kinds: Kinds,
}

/// `{kind: count}` in the order the kinds first occur (a Python dict), serialised as a JSON object.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Kinds(pub Vec<(String, usize)>);

impl Kinds {
    /// The count of one kind.
    #[must_use]
    pub fn get(&self, kind: &str) -> Option<&usize> {
        self.0.iter().find(|(k, _)| k == kind).map(|(_, n)| n)
    }
}

impl Serialize for Kinds {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut m = s.serialize_map(Some(self.0.len()))?;
        for (k, n) in &self.0 {
            m.serialize_entry(k, n)?;
        }
        m.end()
    }
}

/// `chunk_document` result.
#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub chunks: Vec<Chunk>,
    pub outline: Vec<serde_json::Value>,
    pub meta_text: String,
    pub adopted_breaks: Vec<usize>,
    pub stats: Stats,
}

/// The `PassConfig` fields the chunker reads (defaults of `tks/passes_config.py`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkConfig {
    pub chunk_target: usize,
    pub chunk_hard_max: usize,
    pub table_row_group: usize,
    pub overlap_max_chars: usize,
    pub min_chunk: usize,
    pub min_adopted_piece: usize,
    pub lead_in_max: usize,
}

impl Default for ChunkConfig {
    fn default() -> Self {
        Self {
            chunk_target: 3000,
            chunk_hard_max: 6000,
            table_row_group: 25,
            overlap_max_chars: 800,
            min_chunk: 600,
            min_adopted_piece: 300,
            lead_in_max: 400,
        }
    }
}
