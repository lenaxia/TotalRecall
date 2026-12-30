//! A compact binary codec for the derived read caches on disk (the search index, registry forms, the mention layer): the Rust side of
//! the reference's `marshal` files (`tks/readcache.py`). Plain data only: strings through a table (each distinct string written once),
//! integers as LEB128, JSON values as tagged nodes. A file that does not decode is ignored and rebuilt, never trusted in part.
use serde_json::{Map, Number, Value};
type HashMap<K, V> = std::collections::HashMap<K, V, std::hash::BuildHasherDefault<crate::corpus::Fnv>>;

/// The writer: a body and the string table it refers to.
#[derive(Debug, Default)]
pub struct Writer {
    body: Vec<u8>,
    strings: Vec<String>,
    ids: HashMap<String, u32>,
}

impl Writer {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn u64(&mut self, mut v: u64) {
        loop {
            let b = u8::try_from(v & 0x7f).unwrap_or(0);
            v >>= 7;
            if v == 0 {
                self.body.push(b);
                return;
            }
            self.body.push(b | 0x80);
        }
    }

    pub fn usize(&mut self, v: usize) {
        self.u64(v as u64);
    }

    pub fn bool(&mut self, v: bool) {
        self.body.push(u8::from(v));
    }

    pub fn f64(&mut self, v: f64) {
        self.body.extend_from_slice(&v.to_le_bytes());
    }

    pub fn str(&mut self, s: &str) {
        let id = if let Some(i) = self.ids.get(s) {
            *i
        } else {
            let i = u32::try_from(self.strings.len()).unwrap_or(u32::MAX);
            let owned = s.to_string();
            self.ids.insert(owned.clone(), i);
            self.strings.push(owned);
            i
        };
        self.u64(u64::from(id));
    }

    /// A string written in place, not through the table (long, rarely repeated text: a row's JSON, its quote).
    pub fn text(&mut self, s: &str) {
        self.usize(s.len());
        self.body.extend_from_slice(s.as_bytes());
    }

    /// Raw bytes written in place, length-prefixed (a fixed-width table its reader slices instead of decoding).
    pub fn bytes(&mut self, b: &[u8]) {
        self.usize(b.len());
        self.body.extend_from_slice(b);
    }

    pub fn opt_str(&mut self, s: Option<&str>) {
        match s {
            None => self.u64(0),
            Some(s) => {
                self.u64(1);
                self.str(s);
            }
        }
    }

    pub fn strs<S: AsRef<str>>(&mut self, v: &[S]) {
        self.usize(v.len());
        for s in v {
            self.str(s.as_ref());
        }
    }

    pub fn value(&mut self, v: &Value) {
        match v {
            Value::Null => self.u64(0),
            Value::Bool(b) => self.u64(if *b { 2 } else { 1 }),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    self.u64(3);
                    self.u64(u64::from_ne_bytes(i.to_ne_bytes()));
                } else if let Some(u) = n.as_u64() {
                    self.u64(4);
                    self.u64(u);
                } else {
                    self.u64(5);
                    self.f64(n.as_f64().unwrap_or(0.0));
                }
            }
            Value::String(s) => {
                self.u64(6);
                self.str(s);
            }
            Value::Array(a) => {
                self.u64(7);
                self.usize(a.len());
                for x in a {
                    self.value(x);
                }
            }
            Value::Object(m) => {
                self.u64(8);
                self.map(m);
            }
        }
    }

    pub fn map(&mut self, m: &Map<String, Value>) {
        self.usize(m.len());
        for (k, x) in m {
            self.str(k);
            self.value(x);
        }
    }

    /// The body alone, for a record that uses no string table (only numbers, [`Writer::text`] and [`Writer::bytes`]): read it with
    /// [`Reader::raw`].
    #[must_use]
    pub fn into_raw(self) -> Vec<u8> {
        self.body
    }

    /// An optional string written in place ([`Writer::text`]).
    pub fn opt_text(&mut self, s: Option<&str>) {
        match s {
            None => self.u64(0),
            Some(s) => {
                self.u64(1);
                self.text(s);
            }
        }
    }

    /// Strings written in place ([`Writer::text`]).
    pub fn texts<S: AsRef<str>>(&mut self, v: &[S]) {
        self.usize(v.len());
        for s in v {
            self.text(s.as_ref());
        }
    }

    /// The file: magic, key, string table, body.
    #[must_use]
    pub fn finish(self, key: &str) -> Vec<u8> {
        let mut head = Writer::new();
        head.body.extend_from_slice(b"TKSRC1\0");
        let kb = key.as_bytes();
        head.usize(kb.len());
        head.body.extend_from_slice(kb);
        head.usize(self.strings.len());
        for s in &self.strings {
            head.usize(s.len());
            head.body.extend_from_slice(s.as_bytes());
        }
        head.body.extend_from_slice(&self.body);
        head.body
    }
}

/// The reader of a [`Writer`] file. Every method answers `None` on a malformed file.
#[derive(Debug)]
pub struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
    strings: std::sync::Arc<Vec<String>>,
}

impl<'a> Reader<'a> {
    /// Open a file written with `key`; `None` when the magic or the key differ.
    #[must_use]
    pub fn open(buf: &'a [u8], key: &str) -> Option<Self> {
        let mut r = Reader {
            buf,
            pos: 0,
            strings: std::sync::Arc::new(Vec::new()),
        };
        if !buf.starts_with(b"TKSRC1\0") {
            return None;
        }
        r.pos = 7;
        let n = r.usize()?;
        if r.raw(n)? != key.as_bytes() {
            return None;
        }
        let n = r.usize()?;
        let mut strings = Vec::with_capacity(n);
        for _ in 0..n {
            let l = r.usize()?;
            strings.push(std::str::from_utf8(r.raw(l)?).ok()?.to_string());
        }
        r.strings = std::sync::Arc::new(strings);
        Some(r)
    }

    /// The reader of a record [`Writer::into_raw`] returned.
    #[must_use]
    pub fn raw_of(buf: &'a [u8]) -> Self {
        Reader {
            buf,
            pos: 0,
            strings: std::sync::Arc::new(Vec::new()),
        }
    }

    /// An optional string [`Writer::opt_text`] wrote.
    pub fn opt_text(&mut self) -> Option<Option<String>> {
        match self.u64()? {
            0 => Some(None),
            1 => Some(Some(self.text()?)),
            _ => None,
        }
    }

    /// Strings [`Writer::texts`] wrote.
    pub fn texts(&mut self) -> Option<Vec<String>> {
        let n = self.usize()?;
        let mut v = Vec::with_capacity(n.min(1 << 16));
        for _ in 0..n {
            v.push(self.text()?);
        }
        Some(v)
    }

    /// A string [`Writer::text`] wrote, borrowed.
    pub fn text_ref(&mut self) -> Option<&'a str> {
        let n = self.usize()?;
        std::str::from_utf8(self.raw(n)?).ok()
    }

    fn raw(&mut self, n: usize) -> Option<&'a [u8]> {
        let e = self.pos.checked_add(n)?;
        let s = self.buf.get(self.pos..e)?;
        self.pos = e;
        Some(s)
    }

    pub fn u64(&mut self) -> Option<u64> {
        let mut v = 0u64;
        let mut shift = 0;
        loop {
            let b = *self.buf.get(self.pos)?;
            self.pos += 1;
            if shift > 63 {
                return None;
            }
            v |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Some(v);
            }
            shift += 7;
        }
    }

    pub fn usize(&mut self) -> Option<usize> {
        usize::try_from(self.u64()?).ok()
    }

    pub fn bool(&mut self) -> Option<bool> {
        let b = *self.buf.get(self.pos)?;
        self.pos += 1;
        Some(b != 0)
    }

    pub fn f64(&mut self) -> Option<f64> {
        let b: [u8; 8] = self.raw(8)?.try_into().ok()?;
        Some(f64::from_le_bytes(b))
    }

    /// The table index of the next string.
    pub fn sid(&mut self) -> Option<usize> {
        self.usize()
    }

    /// A string of the table by index.
    #[must_use]
    pub fn string(&self, i: usize) -> Option<&str> {
        self.strings.get(i).map(String::as_str)
    }

    /// A string of the table, borrowed.
    pub fn sref(&mut self) -> Option<&str> {
        let i = self.usize()?;
        self.strings.get(i).map(String::as_str)
    }

    pub fn str(&mut self) -> Option<String> {
        self.sref().map(str::to_string)
    }

    /// A string [`Writer::text`] wrote.
    pub fn text(&mut self) -> Option<String> {
        let n = self.usize()?;
        Some(std::str::from_utf8(self.raw(n)?).ok()?.to_string())
    }

    /// The bytes [`Writer::bytes`] wrote, borrowed from the file.
    pub fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.usize()?;
        self.raw(n)
    }

    pub fn opt_str(&mut self) -> Option<Option<String>> {
        match self.u64()? {
            0 => Some(None),
            1 => Some(Some(self.str()?)),
            _ => None,
        }
    }

    pub fn strs(&mut self) -> Option<Vec<String>> {
        let n = self.usize()?;
        let mut v = Vec::with_capacity(n.min(1 << 20));
        for _ in 0..n {
            v.push(self.str()?);
        }
        Some(v)
    }

    pub fn value(&mut self) -> Option<Value> {
        Some(match self.u64()? {
            0 => Value::Null,
            1 => Value::Bool(false),
            2 => Value::Bool(true),
            3 => Value::Number(i64::from_ne_bytes(self.u64()?.to_ne_bytes()).into()),
            4 => Value::Number(self.u64()?.into()),
            5 => Value::Number(Number::from_f64(self.f64()?)?),
            6 => Value::String(self.str()?),
            7 => {
                let n = self.usize()?;
                let mut a = Vec::with_capacity(n.min(1 << 20));
                for _ in 0..n {
                    a.push(self.value()?);
                }
                Value::Array(a)
            }
            8 => Value::Object(self.map()?),
            _ => return None,
        })
    }

    pub fn map(&mut self) -> Option<Map<String, Value>> {
        let n = self.usize()?;
        let mut m = Map::with_capacity(n.min(1 << 16));
        for _ in 0..n {
            let k = self.str()?;
            m.insert(k, self.value()?);
        }
        Some(m)
    }

    /// The whole file was read.
    #[must_use]
    pub fn done(&self) -> bool {
        self.pos == self.buf.len()
    }
}

/// A file of byte sections read in place (the search index: postings and rows are read when a query touches them, not decoded
/// up front): `TKSSEC1\0`, the section count (u32), per section its offset and length (u64 each, little-endian), the sections.
/// Positional reads of an open file: a writer replaces the file by a rename, so an open reader keeps reading the file it opened.
#[derive(Debug)]
pub struct Sections {
    file: std::fs::File,
    table: Vec<(u64, u64)>,
}

const SECTIONS_MAGIC: &[u8; 8] = b"TKSSEC1\0";

impl Sections {
    /// The file's bytes for `parts` (written with [`write_file`]).
    #[must_use]
    pub fn build(parts: &[&[u8]]) -> Vec<u8> {
        let head = 12 + 16 * parts.len();
        let mut out = Vec::with_capacity(head + parts.iter().map(|p| p.len()).sum::<usize>());
        out.extend_from_slice(SECTIONS_MAGIC);
        out.extend_from_slice(&u32::try_from(parts.len()).unwrap_or(u32::MAX).to_le_bytes());
        let mut at = head as u64;
        for p in parts {
            out.extend_from_slice(&at.to_le_bytes());
            out.extend_from_slice(&(p.len() as u64).to_le_bytes());
            at += p.len() as u64;
        }
        for p in parts {
            out.extend_from_slice(p);
        }
        out
    }

    /// Open a sections file; `None` when it is not one or its length is not what its table says.
    #[must_use]
    pub fn open(path: &std::path::Path) -> Option<Self> {
        let file = std::fs::File::open(path).ok()?;
        let len = file.metadata().ok()?.len();
        let mut head = [0u8; 12];
        read_exact_at(&file, &mut head, 0)?;
        if &head[..8] != SECTIONS_MAGIC {
            return None;
        }
        let n = u32::from_le_bytes(head[8..12].try_into().ok()?) as usize;
        let mut t = vec![0u8; n.checked_mul(16)?];
        read_exact_at(&file, &mut t, 12)?;
        let table: Vec<(u64, u64)> = t
            .as_chunks::<16>()
            .0
            .iter()
            .filter_map(|c| {
                Some((
                    u64::from_le_bytes(c[..8].try_into().ok()?),
                    u64::from_le_bytes(c[8..].try_into().ok()?),
                ))
            })
            .collect();
        let mut at = 12 + 16 * n as u64;
        for (off, l) in &table {
            if *off != at {
                return None;
            }
            at = at.checked_add(*l)?;
        }
        (at == len).then_some(Self { file, table })
    }

    /// The length of section `i`.
    #[must_use]
    pub fn len_of(&self, i: usize) -> Option<u64> {
        self.table.get(i).map(|t| t.1)
    }

    /// `len` bytes of section `i` from `off`; `None` past its end or on a read error.
    #[must_use]
    pub fn read(&self, i: usize, off: u64, len: usize) -> Option<Vec<u8>> {
        let (start, slen) = *self.table.get(i)?;
        if off.checked_add(len as u64)? > slen {
            return None;
        }
        let mut b = vec![0u8; len];
        read_exact_at(&self.file, &mut b, start + off)?;
        Some(b)
    }

    /// The whole of section `i`.
    #[must_use]
    pub fn read_all(&self, i: usize) -> Option<Vec<u8>> {
        self.read(i, 0, usize::try_from(self.len_of(i)?).ok()?)
    }
}

#[cfg(unix)]
fn read_exact_at(f: &std::fs::File, buf: &mut [u8], off: u64) -> Option<()> {
    use std::os::unix::fs::FileExt as _;
    f.read_exact_at(buf, off).ok()
}

#[cfg(not(unix))]
fn read_exact_at(f: &std::fs::File, buf: &mut [u8], off: u64) -> Option<()> {
    use std::io::{Read as _, Seek as _};
    let mut f = f.try_clone().ok()?;
    f.seek(std::io::SeekFrom::Start(off)).ok()?;
    f.read_exact(buf).ok()
}

/// The FNV-1a lanes of [`value_sig`].
struct Sig([u64; 2]);

impl Sig {
    fn put(&mut self, b: &[u8]) {
        for x in b {
            self.0[0] = (self.0[0] ^ u64::from(*x)).wrapping_mul(0x0100_0000_01b3);
            self.0[1] = (self.0[1] ^ u64::from(*x)).wrapping_mul(0x0000_0100_0000_01b3 ^ 0x9e37);
        }
    }

    fn len(&mut self, n: usize) {
        self.put(&(n as u64).to_le_bytes());
    }

    fn map(&mut self, m: &Map<String, Value>) {
        self.put(b"{");
        self.len(m.len());
        for (k, x) in m {
            self.len(k.len());
            self.put(k.as_bytes());
            self.value(x);
        }
    }

    fn value(&mut self, v: &Value) {
        match v {
            Value::Null => self.put(b"n"),
            Value::Bool(b) => self.put(if *b { b"t" } else { b"f" }),
            Value::Number(n) => {
                self.put(b"#");
                self.put(n.to_string().as_bytes());
            }
            Value::String(s) => {
                self.put(b"s");
                self.len(s.len());
                self.put(s.as_bytes());
            }
            Value::Array(a) => {
                self.put(b"[");
                self.len(a.len());
                for x in a {
                    self.value(x);
                }
            }
            Value::Object(m) => self.map(m),
        }
    }

    fn hex(&self) -> String {
        format!("{:016x}{:016x}", self.0[0], self.0[1])
    }
}

/// A 128-bit digest of a JSON object (two FNV-1a lanes over its structure, keys in order), hex: the signature of a source row
/// (`Index._sig`).
#[must_use]
pub fn map_sig(m: &Map<String, Value>) -> String {
    let mut h = Sig([0xcbf2_9ce4_8422_2325, 0x6c62_272e_07bb_0142]);
    h.map(m);
    h.hex()
}

/// Write `bytes` to `path` atomically (a temporary sibling, then rename), mode 600, its directory created mode 700. Errors are
/// ignored: a read-only directory caches nothing and fails nothing.
pub fn write_file(path: &std::path::Path, bytes: &[u8]) {
    let _ = tks_core::fsio::write_atomic(
        path,
        bytes,
        tks_core::fsio::Atomic {
            private: true,
            sync: false,
        },
    );
}

/// The code key of the caches: the format and the identity of the running executable (its size and modification time): a rebuilt
/// binary never reads a cache an older one wrote (the reference hashes the source of the modules that build a cache, tks/cachekey.py).
#[must_use]
pub fn code_key() -> String {
    static K: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    K.get_or_init(|| {
        let exe = std::env::current_exe()
            .ok()
            .and_then(|p| std::fs::metadata(p).ok());
        let (len, mt) = exe.map_or((0, 0), |m| (m.len(), tks_core::fsio::mtime_ns(&m)));
        format!("rs1:{}:{len}:{mt}", env!("CARGO_PKG_VERSION"))
    })
    .clone()
}

/// The directory name of this binary's read caches inside a workspace's cache directory (`rs-<16 hex>`, a 64-bit FNV-1a digest of
/// [`code_key`]). MV-1: every binary keeps its own files, so two binaries reading one workspace (an MCP server still running the
/// previous build beside the new `current`) never rebuild and overwrite each other's caches; each builds its own once per state of
/// the database.
#[must_use]
pub fn version_tag() -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in code_key().bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{VERSION_PREFIX}{h:016x}")
}

/// The prefix of every [`version_tag`].
pub const VERSION_PREFIX: &str = "rs-";

/// Disk caches are on unless `TKS_INDEX_CACHE=0` (as the reference).
#[must_use]
pub fn enabled() -> bool {
    std::env::var("TKS_INDEX_CACHE").map_or(true, |v| v != "0")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn round_trip() {
        let v = json!({"a": [1, -2, 3.5, null, true, "x", {"b": "x"}], "u": u64::MAX, "s": ""});
        let mut w = Writer::new();
        w.value(&v);
        w.strs(&["p", "q", "p"]);
        w.opt_str(None);
        w.f64(0.1);
        let b = w.finish("k");
        assert!(Reader::open(&b, "other").is_none());
        let mut r = Reader::open(&b, "k").expect("open");
        assert_eq!(r.value(), Some(v));
        assert_eq!(r.strs(), Some(vec!["p".into(), "q".into(), "p".into()]));
        assert_eq!(r.opt_str(), Some(None));
        assert_eq!(r.f64(), Some(0.1));
        assert!(r.done());
    }
}
