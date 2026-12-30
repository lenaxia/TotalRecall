//! Port of Python's `difflib.SequenceMatcher(None, a, b, autojunk=False)` (no junk function, no popular-element heuristic):
//! `find_longest_match`, `get_matching_blocks` and `get_opcodes`, with the same tie-breaking (earliest in `a`, then earliest in
//! `b`) and the same adjacent-block collapsing, because the matcher's token alignment depends on which opcodes come out.

use std::collections::HashMap;

/// Matching block `(i, j, size)`: `a[i..i+size] == b[j..j+size]`.
pub type Block = (usize, usize, usize);

/// Tag of an opcode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tag {
    Replace,
    Delete,
    Insert,
    Equal,
}

/// `(tag, i1, i2, j1, j2)`.
pub type Opcode = (Tag, usize, usize, usize, usize);

struct Matcher<'a, T> {
    a: &'a [T],
    b: &'a [T],
    b2j: HashMap<&'a T, Vec<usize>>,
}

impl<'a, T: Eq + std::hash::Hash> Matcher<'a, T> {
    fn new(a: &'a [T], b: &'a [T]) -> Self {
        let mut b2j: HashMap<&T, Vec<usize>> = HashMap::new();
        for (j, elt) in b.iter().enumerate() {
            b2j.entry(elt).or_default().push(j);
        }
        Self { a, b, b2j }
    }

    /// Longest matching block in `a[alo..ahi]`, `b[blo..bhi]`; ties go to the smallest `i`, then the smallest `j`.
    fn find_longest_match(&self, alo: usize, ahi: usize, blo: usize, bhi: usize) -> Block {
        let (mut best_i, mut best_j, mut best_size) = (alo, blo, 0usize);
        let mut j2len: HashMap<usize, usize> = HashMap::new();
        for i in alo..ahi {
            let mut newj2len: HashMap<usize, usize> = HashMap::new();
            if let Some(js) = self.b2j.get(&self.a[i]) {
                for &j in js {
                    if j < blo {
                        continue;
                    }
                    if j >= bhi {
                        break;
                    }
                    let k = j.checked_sub(1).and_then(|p| j2len.get(&p)).copied().unwrap_or(0) + 1;
                    newj2len.insert(j, k);
                    if k > best_size {
                        best_i = i + 1 - k;
                        best_j = j + 1 - k;
                        best_size = k;
                    }
                }
            }
            j2len = newj2len;
        }
        // Extend with equal elements on both sides (no junk, so these loops never move; kept for fidelity).
        while best_i > alo && best_j > blo && self.a[best_i - 1] == self.b[best_j - 1] {
            best_i -= 1;
            best_j -= 1;
            best_size += 1;
        }
        while best_i + best_size < ahi
            && best_j + best_size < bhi
            && self.a[best_i + best_size] == self.b[best_j + best_size]
        {
            best_size += 1;
        }
        (best_i, best_j, best_size)
    }

    fn matching_blocks(&self) -> Vec<Block> {
        let (la, lb) = (self.a.len(), self.b.len());
        let mut queue = vec![(0usize, la, 0usize, lb)];
        let mut blocks: Vec<Block> = Vec::new();
        while let Some((alo, ahi, blo, bhi)) = queue.pop() {
            let (i, j, k) = self.find_longest_match(alo, ahi, blo, bhi);
            if k > 0 {
                blocks.push((i, j, k));
                if alo < i && blo < j {
                    queue.push((alo, i, blo, j));
                }
                if i + k < ahi && j + k < bhi {
                    queue.push((i + k, ahi, j + k, bhi));
                }
            }
        }
        blocks.sort_unstable();
        let (mut i1, mut j1, mut k1) = (0usize, 0usize, 0usize);
        let mut out: Vec<Block> = Vec::new();
        for (i2, j2, k2) in blocks {
            if i1 + k1 == i2 && j1 + k1 == j2 {
                k1 += k2;
            } else {
                if k1 > 0 {
                    out.push((i1, j1, k1));
                }
                (i1, j1, k1) = (i2, j2, k2);
            }
        }
        if k1 > 0 {
            out.push((i1, j1, k1));
        }
        out.push((la, lb, 0));
        out
    }
}

/// `SequenceMatcher(None, a, b, autojunk=False).get_matching_blocks()`.
#[must_use]
pub fn matching_blocks<T: Eq + std::hash::Hash>(a: &[T], b: &[T]) -> Vec<Block> {
    Matcher::new(a, b).matching_blocks()
}

/// `SequenceMatcher(None, a, b, autojunk=False).get_opcodes()`.
#[must_use]
pub fn opcodes<T: Eq + std::hash::Hash>(a: &[T], b: &[T]) -> Vec<Opcode> {
    let (mut i, mut j) = (0usize, 0usize);
    let mut out = Vec::new();
    for (ai, bj, size) in matching_blocks(a, b) {
        let tag = if i < ai && j < bj {
            Some(Tag::Replace)
        } else if i < ai {
            Some(Tag::Delete)
        } else if j < bj {
            Some(Tag::Insert)
        } else {
            None
        };
        if let Some(tag) = tag {
            out.push((tag, i, ai, j, bj));
        }
        (i, j) = (ai + size, bj + size);
        if size > 0 {
            out.push((Tag::Equal, i - size, i, j - size, j));
        }
    }
    out
}

/// `_calculate_ratio(matches, length)`: `2.0 * matches / length`, `1.0` for two empty sequences.
fn calc_ratio(matches: usize, length: usize) -> f64 {
    if length == 0 {
        return 1.0;
    }
    #[allow(clippy::cast_precision_loss)] // sequence lengths are far below 2^52
    {
        2.0 * matches as f64 / length as f64
    }
}

/// `SequenceMatcher(None, a, b, autojunk=False).ratio()`: twice the number of matched elements over the total length.
#[must_use]
pub fn ratio<T: Eq + std::hash::Hash>(a: &[T], b: &[T]) -> f64 {
    let matches: usize = matching_blocks(a, b).iter().map(|&(_, _, k)| k).sum();
    calc_ratio(matches, a.len() + b.len())
}

/// `SequenceMatcher.real_quick_ratio()`: an upper bound from the lengths alone.
#[must_use]
pub fn real_quick_ratio<T>(a: &[T], b: &[T]) -> f64 {
    calc_ratio(a.len().min(b.len()), a.len() + b.len())
}

/// `SequenceMatcher.quick_ratio()`: an upper bound from the multiset of elements.
#[must_use]
pub fn quick_ratio<T: Eq + std::hash::Hash>(a: &[T], b: &[T]) -> f64 {
    let mut full: HashMap<&T, usize> = HashMap::new();
    for x in b {
        *full.entry(x).or_insert(0) += 1;
    }
    let mut avail: HashMap<&T, isize> = HashMap::new();
    let mut matches = 0usize;
    for x in a {
        let numb = match avail.get(x) {
            Some(n) => *n,
            #[allow(clippy::cast_possible_wrap)] // a count of elements of a slice
            None => full.get(x).copied().unwrap_or(0) as isize,
        };
        avail.insert(x, numb - 1);
        if numb > 0 {
            matches += 1;
        }
    }
    calc_ratio(matches, a.len() + b.len())
}
