//! The pair-score memo, the bounded ratio and the persistent pair-score cache of `tks/candidates.py` (`SCORE_MEMO`, `_RATIO_MEMO`,
//! `bounded_levenshtein`, `_ratio_at_least`, `persistent_scores`, `score_cache_path`). Performance only: every function returns
//! exactly what the uncached computation returns.
//!
//! The memos are per thread (a scoring pass runs on one thread). The disk file is this port's own
//! (`<corpus_out>/cache/<name>-rs.bin`, DECISIONS RF-5): Python's `marshal` keys digest `repr(key)`, which only Python produces.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// `SCORE_MEMO_MAX`: the memo is cleared when it reaches this many pairs.
pub const SCORE_MEMO_MAX: usize = 3_000_000;
/// `_RATIO_MEMO` is cleared above this many entries.
pub const RATIO_MEMO_MAX: usize = 2_000_000;
const MAGIC: &[u8] = b"TKS-PAIR-SCORES-RS 1\n";

/// A fast 64-bit hash (`FxHash`'s multiply-rotate) for memo fingerprints; a fingerprint is always verified against the full key.
#[derive(Default, Clone, Copy)]
struct Fx(u64);

impl std::hash::Hasher for Fx {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        for w in words {
            self.write_u64(u64::from_le_bytes(*w));
        }
        for &x in rest {
            self.write_u64(u64::from(x));
        }
    }
    fn write_u64(&mut self, x: u64) {
        self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn write_u8(&mut self, x: u8) {
        self.write_u64(u64::from(x));
    }
    fn write_usize(&mut self, x: usize) {
        self.write_u64(x as u64);
    }
}

/// The hasher of a map whose keys are already fingerprints.
#[derive(Default, Clone, Copy)]
struct Id(u64);

impl std::hash::Hasher for Id {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &x in bytes {
            self.0 = self.0.rotate_left(8) ^ u64::from(x);
        }
    }
    fn write_u64(&mut self, x: u64) {
        self.0 = x;
    }
}

type IdMap<V> = HashMap<u64, V, std::hash::BuildHasherDefault<Id>>;
/// Compact keys are digests already: their bytes are the hash.
type DiskMap = HashMap<[u8; 16], Scored, std::hash::BuildHasherDefault<Id>>;

fn fx(f: impl FnOnce(&mut Fx)) -> u64 {
    use std::hash::Hasher as _;
    let mut h = Fx(0);
    f(&mut h);
    h.finish()
}

/// What a pair score depends on: the two raw strings, the person flags and the listed weight of every stemmed token of the two
/// forms (an unlisted token's weight is a function of the token), in sorted token order.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ScoreKey {
    a: String,
    b: String,
    a_person: bool,
    b_person: bool,
    w: Vec<Option<u64>>,
}

/// The borrowed form of a [`ScoreKey`], built per call without copying the strings.
pub(crate) struct KeyRef<'k> {
    a: &'k str,
    b: &'k str,
    a_person: bool,
    b_person: bool,
    w: Vec<Option<u64>>,
}

impl<'k> KeyRef<'k> {
    pub(crate) fn of(
        a: &'k crate::Form,
        b: &'k crate::Form,
        w: &crate::Weights,
        a_person: bool,
        b_person: bool,
    ) -> Self {
        // in token order of a then b: the tokens are a function of the raw strings, so this carries the same information as the
        // reference's sorted token set, without the sort
        let w = if w.is_empty() {
            Vec::new()
        } else {
            a.stoks
                .iter()
                .chain(b.stoks.iter())
                .map(|t| w.get(t.as_str()).map(|x| x.to_bits()))
                .collect()
        };
        Self {
            a: &a.raw,
            b: &b.raw,
            a_person,
            b_person,
            w,
        }
    }

    fn fingerprint(&self) -> u64 {
        use std::hash::Hash as _;
        fx(|h| {
            self.a.hash(h);
            self.b.hash(h);
            (self.a_person, self.b_person).hash(h);
            self.w.hash(h);
        })
    }

    fn is(&self, k: &ScoreKey) -> bool {
        self.a == k.a
            && self.b == k.b
            && self.a_person == k.a_person
            && self.b_person == k.b_person
            && self.w == k.w
    }

    /// `_compact_key`: a 128-bit digest of the key (two keyed SipHash-2-4 passes; cheaper than a cryptographic digest, and the file
    /// is a cache of a pure function, so a toolchain whose hasher differs only misses).
    fn compact(&self) -> [u8; 16] {
        use std::hash::{Hash as _, Hasher as _};
        let half = |seed: u64| {
            #[allow(deprecated)]
            let mut h = std::hash::SipHasher::new_with_keys(seed, !seed);
            self.a.hash(&mut h);
            self.b.hash(&mut h);
            (self.a_person, self.b_person).hash(&mut h);
            self.w.hash(&mut h);
            h.finish()
        };
        let mut out = [0u8; 16];
        out[..8].copy_from_slice(&half(0x746b_735f_7061_6972).to_le_bytes());
        out[8..].copy_from_slice(&half(0x7363_6f72_6573_5f31).to_le_bytes());
        out
    }

    fn owned(self) -> ScoreKey {
        ScoreKey {
            a: self.a.to_string(),
            b: self.b.to_string(),
            a_person: self.a_person,
            b_person: self.b_person,
            w: self.w,
        }
    }
}

pub(crate) type Scored = Rc<(f64, Vec<String>)>;

#[derive(Default)]
struct Disk {
    /// nesting depth of [`PersistentScores`]
    depth: usize,
    loaded: DiskMap,
    used: DiskMap,
}

type RatioMemo = IdMap<(Box<str>, Box<str>, u64, f64)>;

thread_local! {
    /// nesting depth of [`MemoScope`] (and [`PersistentScores`], which opens one)
    static ON: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SCORES: RefCell<IdMap<(ScoreKey, Scored)>> = RefCell::new(IdMap::default());
    static RATIOS: RefCell<RatioMemo> = RefCell::new(IdMap::default());
    static DISK: RefCell<Disk> = RefCell::new(Disk::default());
}

/// `score_forms` through the memo (and, inside a [`PersistentScores`] scope, the disk cache); `compute` is the uncached score.
/// A fingerprint shared by two different keys (vanishingly rare) keeps the first in the memo and computes the second.
pub(crate) fn scored(key: KeyRef<'_>, compute: impl FnOnce() -> (f64, Vec<String>)) -> Scored {
    if DISK.with(|d| d.borrow().depth > 0) {
        // inside a disk scope the pairs are kept under their compact key (the in-process memo would only add an insert per pair)
        let ck = key.compact();
        let hit = DISK.with(|d| {
            let d = d.borrow();
            d.used.get(&ck).or_else(|| d.loaded.get(&ck)).cloned()
        });
        let v = hit.unwrap_or_else(|| Rc::new(compute()));
        DISK.with(|d| d.borrow_mut().used.insert(ck, Rc::clone(&v)));
        return v;
    }
    let fp = key.fingerprint();
    let (hit, taken) = SCORES.with(|m| match m.borrow().get(&fp) {
        Some((k, v)) if key.is(k) => (Some(Rc::clone(v)), true),
        Some(_) => (None, true),
        None => (None, false),
    });
    if let Some(v) = hit {
        return v;
    }
    let v = Rc::new(compute());
    if !taken {
        SCORES.with(|m| {
            let mut m = m.borrow_mut();
            if m.len() >= SCORE_MEMO_MAX {
                m.clear();
            }
            m.insert(fp, (key.owned(), Rc::clone(&v)));
        });
    }
    v
}

/// While a `MemoScope` lives, [`crate::score_forms`] and [`ratio_at_least`] on this thread are memoised (`SCORE_MEMO`,
/// `_RATIO_MEMO`). Outside one they compute directly: filling the memo costs about as much as scoring a pair in this port, so it is
/// only worth it where pairs repeat (a clustering followed by the classification of its groups; DECISIONS RF-5). The memo outlives
/// the scope (it is a cache of a pure function) and is bounded by [`SCORE_MEMO_MAX`] / [`RATIO_MEMO_MAX`].
#[derive(Debug)]
pub struct MemoScope(());

impl MemoScope {
    #[must_use]
    pub fn open() -> Self {
        ON.set(ON.get() + 1);
        Self(())
    }
}

impl Drop for MemoScope {
    fn drop(&mut self) {
        ON.set(ON.get().saturating_sub(1));
    }
}

/// Whether a [`MemoScope`] is open on this thread.
#[must_use]
pub fn active() -> bool {
    ON.get() > 0
}

/// Clear the per-thread memos (tests and benchmarks; results never depend on them).
pub fn clear_memos() {
    SCORES.with(|m| m.borrow_mut().clear());
    RATIOS.with(|m| m.borrow_mut().clear());
}

/// `bounded_levenshtein(a, b, k)`: the edit distance when it is at most `k`, else `k + 1` (Ukkonen's diagonal band).
#[must_use]
pub fn bounded_levenshtein(a: &[char], b: &[char], k: usize) -> usize {
    if a == b {
        return 0;
    }
    let (la, lb) = (a.len(), b.len());
    if la.abs_diff(lb) > k {
        return k + 1;
    }
    if la == 0 || lb == 0 {
        return la.max(lb);
    }
    let big = k + 1;
    let mut prev: Vec<usize> = (0..=lb).map(|j| if j <= k { j } else { big }).collect();
    let mut cur = vec![big; lb + 1];
    for i in 1..=la {
        let (lo, hi) = (1.max(i.saturating_sub(k)), lb.min(i + k));
        cur.fill(big);
        cur[0] = if i <= k { i } else { big };
        let ca = a[i - 1];
        let mut best = if lo == 1 { cur[0] } else { big };
        for j in lo..=hi {
            let v = (prev[j - 1] + usize::from(ca != b[j - 1]))
                .min(prev[j] + 1)
                .min(cur[j - 1] + 1)
                .min(big);
            cur[j] = v;
            best = best.min(v);
        }
        if best > k {
            return big;
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    if prev[lb] <= k { prev[lb] } else { big }
}

#[allow(clippy::cast_precision_loss)]
fn num(x: usize) -> f64 {
    x as f64
}

/// `_ratio_at_least(a, b, floor)`: [`crate::ratio`] when it is `>= floor`, else `0.0` (every caller only compares the ratio with
/// `floor` and uses it above it). Memoised per thread.
#[must_use]
#[allow(clippy::many_single_char_names)]
pub fn ratio_at_least(a: &str, b: &str, floor: f64) -> f64 {
    if ON.get() == 0 {
        return bounded_ratio(a, b, floor);
    }
    let (x, y) = if a <= b { (a, b) } else { (b, a) };
    let fp = fx(|h| {
        use std::hash::Hash as _;
        x.hash(h);
        y.hash(h);
        floor.to_bits().hash(h);
    });
    let (hit, taken) = RATIOS.with(|m| match m.borrow().get(&fp) {
        Some((p, q, f, r)) if &**p == x && &**q == y && *f == floor.to_bits() => (Some(*r), true),
        Some(_) => (None, true),
        None => (None, false),
    });
    if let Some(r) = hit {
        return r;
    }
    let r = bounded_ratio(a, b, floor);
    if !taken {
        RATIOS.with(|mm| {
            let mut mm = mm.borrow_mut();
            if mm.len() > RATIO_MEMO_MAX {
                mm.clear();
            }
            mm.insert(fp, (x.into(), y.into(), floor.to_bits(), r));
        });
    }
    r
}

/// The bounded ratio itself (no memo).
#[allow(clippy::many_single_char_names)]
fn bounded_ratio(a: &str, b: &str, floor: f64) -> f64 {
    let (ca, cb): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let m = ca.len().max(cb.len());
    if m == 0 {
        1.0
    } else {
        // ratio >= floor  <=>  distance <= k, with k found by the same float test the callers apply
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let mut k = m.min(((1.0 - floor) * num(m)) as usize + 1);
        while k > 0 && 1.0 - num(k) / num(m) < floor {
            k -= 1;
        }
        let d = bounded_levenshtein(&ca, &cb, k);
        let r = if d <= k { 1.0 - num(d) / num(m) } else { 0.0 };
        if r < floor { 0.0 } else { r }
    }
}

/// `_score_code_version`: a digest of the code a pair score depends on; a file written by other code is ignored. SG-0: computed by
/// `build.rs` from the same sources (this crate's lib, pychars, difflib and memo, tks-textnorm's lib and lone) and the package version,
/// so the binary does not carry their text.
#[must_use]
pub fn score_code_version() -> String {
    env!("TKS_SCORE_CODE_VERSION").to_string()
}

/// `score_cache_path(store, name)`: `<corpus_out>/cache/<name>.rs.bin` for a writable workspace, `None` for a read-only one. Keyed by
/// the scorer's source ([`score_code_version`]), not by the executable as the read caches are: pair scores survive a rebuild that
/// does not change the scorer.
#[must_use]
pub fn score_cache_path(corpus_out: &Path, name: &str, readonly: bool) -> Option<PathBuf> {
    let stem = name.strip_suffix(".marshal").unwrap_or(name);
    (!readonly).then(|| corpus_out.join("cache").join(format!("{stem}.rs.bin")))
}

fn read_file(path: &Path) -> Option<DiskMap> {
    let buf = std::fs::read(path).ok()?;
    let rest = buf.strip_prefix(MAGIC)?;
    let ver = score_code_version();
    let rest = rest.strip_prefix(ver.as_bytes())?.strip_prefix(b"\n")?;
    let mut out = DiskMap::default();
    let mut p = rest;
    let take = |p: &mut &[u8], n: usize| -> Option<Vec<u8>> {
        if p.len() < n {
            return None;
        }
        let (h, t) = p.split_at(n);
        *p = t;
        Some(h.to_vec())
    };
    while !p.is_empty() {
        let k: [u8; 16] = take(&mut p, 16)?.try_into().ok()?;
        let sc = f64::from_bits(u64::from_le_bytes(take(&mut p, 8)?.try_into().ok()?));
        let n = u32::from_le_bytes(take(&mut p, 4)?.try_into().ok()?);
        let mut why = Vec::new();
        for _ in 0..n {
            let l = u32::from_le_bytes(take(&mut p, 4)?.try_into().ok()?) as usize;
            why.push(String::from_utf8(take(&mut p, l)?).ok()?);
        }
        out.insert(k, Rc::new((sc, why)));
    }
    Some(out)
}

fn write_file(path: &Path, used: &DiskMap) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let mut buf = Vec::with_capacity(64 * used.len() + 64);
    buf.extend_from_slice(MAGIC);
    buf.extend_from_slice(score_code_version().as_bytes());
    buf.push(b'\n');
    let mut keys: Vec<&[u8; 16]> = used.keys().collect();
    keys.sort_unstable();
    for k in keys {
        let v = &used[k];
        buf.extend_from_slice(k);
        buf.extend_from_slice(&v.0.to_bits().to_le_bytes());
        buf.extend_from_slice(&u32::try_from(v.1.len()).unwrap_or(u32::MAX).to_le_bytes());
        for s in &v.1 {
            buf.extend_from_slice(&u32::try_from(s.len()).unwrap_or(u32::MAX).to_le_bytes());
            buf.extend_from_slice(s.as_bytes());
        }
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!("{name}.tmp{}", std::process::id()));
    let mut fh = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    fh.write_all(&buf)?;
    drop(fh);
    std::fs::rename(&tmp, path)
}

/// `with persistent_scores(path):` as a guard: while it lives, the pair scores asked on this thread are also looked up in (and, when
/// it drops, written back to) `path`. Nested guards share the outermost one; `None` is a no-op. A missing, foreign or unreadable file
/// is ignored, and so is a failed write (it is only a cache). Call [`PersistentScores::abandon`] on an error path to skip the write,
/// as the reference does when its scope raises.
#[derive(Debug)]
pub struct PersistentScores {
    path: Option<PathBuf>,
    write: bool,
    _memo: MemoScope,
}

impl PersistentScores {
    #[must_use]
    pub fn open(path: Option<PathBuf>) -> Self {
        if path.is_some() {
            DISK.with(|d| {
                let mut d = d.borrow_mut();
                if d.depth == 0 {
                    d.used.clear();
                    d.loaded = path.as_deref().and_then(read_file).unwrap_or_default();
                    let n = d.loaded.len();
                    d.used.reserve(n);
                }
                d.depth += 1;
            });
        }
        Self {
            path,
            write: true,
            _memo: MemoScope::open(),
        }
    }

    /// Leave the scope without writing the file (the reference skips the write when the scope raised).
    pub fn abandon(mut self) {
        self.write = false;
    }
}

impl Drop for PersistentScores {
    fn drop(&mut self) {
        let Some(path) = &self.path else { return };
        DISK.with(|d| {
            let mut d = d.borrow_mut();
            d.depth = d.depth.saturating_sub(1);
            if d.depth > 0 {
                return;
            }
            let changed = d.used.len() != d.loaded.len() || d.used.keys().any(|k| !d.loaded.contains_key(k));
            if changed && self.write {
                let _ = write_file(path, &d.used);
            }
            d.loaded.clear();
            d.used.clear();
        });
    }
}

#[cfg(test)]
mod sg0_tests {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;

    /// SG-0 (sg-fix), class `class_score_digest_is_the_hash_of_the_scorer_sources`: the digest `build.rs` bakes in is the one the run
    /// time hash of the same sources gave before (lib, pychars, difflib, memo, tks-textnorm lib and lone, the package version), so a
    /// pair-score file is kept exactly when its scorer is unchanged; and it has the cache key's shape (16 lower-case hex digits).
    #[test]
    fn class_score_digest_is_the_hash_of_the_scorer_sources() {
        let mut h = Sha256::new();
        for src in [
            include_str!("lib.rs"),
            include_str!("pychars.rs"),
            include_str!("difflib.rs"),
            include_str!("memo.rs"),
            include_str!("../../tks-textnorm/src/lib.rs"),
            include_str!("../../tks-textnorm/src/lone.rs"),
        ] {
            h.update(src.as_bytes());
        }
        h.update(env!("CARGO_PKG_VERSION").as_bytes());
        let want = h.finalize().iter().take(8).fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        });
        let got = super::score_code_version();
        assert_eq!(got, want);
        assert!(
            got.len() == 16
                && got
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        // a changed source changes the digest (the near-miss: the cache must not survive a scorer edit)
        let mut h2 = Sha256::new();
        h2.update(b"fn other() {}");
        h2.update(env!("CARGO_PKG_VERSION").as_bytes());
        assert_ne!(h2.finalize()[..8], hex(&got)[..]);
    }

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap_or(0))
            .collect()
    }
}
