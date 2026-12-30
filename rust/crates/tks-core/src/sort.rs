//! Stable sorts compiled once (size-window, DECISIONS SW-3).
//!
//! `slice::sort_by(f)` monomorphizes the whole merge sort for every element type and closure, in every crate that calls it: about
//! 1.5 MB of the shipped binary was sort code. [`SortDyn`] sorts a permutation of indices with one non-generic routine and then moves
//! the elements into place, so a call site costs its comparator and a small permutation step. The result is exactly the stable sort's:
//! equal elements keep their order, as with `sort`, `sort_by`, `sort_by_key` and `sort_by_cached_key`.

use std::cmp::Ordering;
#[cfg(doc)]
use std::collections::BTreeMap;

/// The stable order of `0..len` under `cmp`: position `i` of the result is the index of the element that belongs at `i`.
#[inline(never)]
pub fn stable_order(len: usize, cmp: &mut dyn FnMut(usize, usize) -> Ordering) -> Vec<usize> {
    let mut order: Vec<usize> = (0..len).collect();
    order.sort_by(|&a, &b| cmp(a, b));
    order
}

/// Rearrange `v` so that `v[i]` becomes the old `v[order[i]]` (`order` is a permutation of `0..v.len()`).
fn apply_order<T>(v: &mut [T], mut order: Vec<usize>) {
    const DONE: usize = usize::MAX;
    for i in 0..v.len() {
        if order[i] == DONE {
            continue;
        }
        let mut j = i;
        loop {
            let k = order[j];
            order[j] = DONE;
            if k == i {
                break;
            }
            v.swap(j, k);
            j = k;
        }
    }
}

/// Stable sorts with a shared body; the same results as the `slice` methods they are named after.
pub trait SortDyn<T> {
    /// [`slice::sort`].
    fn sort_dyn(&mut self)
    where
        T: Ord;
    /// [`slice::sort_by`].
    fn sort_by_dyn<F: FnMut(&T, &T) -> Ordering>(&mut self, cmp: F);
    /// [`slice::sort_by_key`].
    fn sort_by_key_dyn<K: Ord, F: FnMut(&T) -> K>(&mut self, key: F);
    /// [`slice::sort_by_cached_key`]: each key computed once.
    fn sort_by_cached_key_dyn<K: Ord, F: FnMut(&T) -> K>(&mut self, key: F);
}

impl<T> SortDyn<T> for [T] {
    fn sort_dyn(&mut self)
    where
        T: Ord,
    {
        self.sort_by_dyn(Ord::cmp);
    }

    fn sort_by_dyn<F: FnMut(&T, &T) -> Ordering>(&mut self, mut cmp: F) {
        if self.len() < 2 {
            return;
        }
        let order = {
            let s: &[T] = self;
            stable_order(s.len(), &mut |a, b| cmp(&s[a], &s[b]))
        };
        apply_order(self, order);
    }

    fn sort_by_key_dyn<K: Ord, F: FnMut(&T) -> K>(&mut self, mut key: F) {
        self.sort_by_dyn(|a, b| key(a).cmp(&key(b)));
    }

    fn sort_by_cached_key_dyn<K: Ord, F: FnMut(&T) -> K>(&mut self, key: F) {
        if self.len() < 2 {
            return;
        }
        let keys: Vec<K> = self.iter().map(key).collect();
        let order = stable_order(keys.len(), &mut |a, b| keys[a].cmp(&keys[b]));
        apply_order(self, order);
    }
}

/// [`BTreeMap::from_iter`] compiled once per key and value type (dist-room DS-3). `collect::<BTreeMap<_, _>>()` sorts its pairs with a
/// stable sort whose closure names the source iterator, so every call site compiled its own merge sort (285 KB of the dist binary).
/// [`CollectBTree::collect_btree`] collects the pairs into a `Vec` (as `from_iter` does first) and hands it to this one function per
/// `(K, V)`, which is `from_iter` itself: the same sort, the same last-value-wins dedup, the same map.
#[inline(never)]
pub fn btree_map_of<K: Ord, V>(pairs: Vec<(K, V)>) -> std::collections::BTreeMap<K, V> {
    pairs.into_iter().collect()
}

/// `iter.collect_btree()`: the same map as `iter.collect::<BTreeMap<_, _>>()`, through [`btree_map_of`].
pub trait CollectBTree<K, V>: Iterator<Item = (K, V)> + Sized {
    /// [`BTreeMap::from_iter`].
    fn collect_btree(self) -> std::collections::BTreeMap<K, V>
    where
        K: Ord,
    {
        btree_map_of(self.collect())
    }
}

impl<K, V, I: Iterator<Item = (K, V)>> CollectBTree<K, V> for I {}

#[cfg(test)]
mod tests {
    use super::SortDyn;

    fn lcg(seed: &mut u64) -> u64 {
        *seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        *seed >> 33
    }

    #[test]
    #[allow(clippy::stable_sort_primitive, clippy::unnecessary_sort_by)]
    fn every_sort_equals_the_std_stable_sort() {
        let mut seed = 7;
        for len in [0usize, 1, 2, 3, 5, 17, 64, 257, 1000] {
            let v: Vec<(u64, usize)> = (0..len).map(|i| (lcg(&mut seed) % 7, i)).collect();
            let mut a = v.clone();
            let mut b = v.clone();
            a.sort_by(|x, y| x.0.cmp(&y.0));
            b.sort_by_dyn(|x, y| x.0.cmp(&y.0));
            assert_eq!(a, b, "sort_by len {len}");
            let (mut a, mut b) = (v.clone(), v.clone());
            a.sort_by_key(|x| std::cmp::Reverse(x.0));
            b.sort_by_key_dyn(|x| std::cmp::Reverse(x.0));
            assert_eq!(a, b, "sort_by_key len {len}");
            let (mut a, mut b) = (v.clone(), v.clone());
            a.sort_by_cached_key(|x| x.0.to_string());
            b.sort_by_cached_key_dyn(|x| x.0.to_string());
            assert_eq!(a, b, "sort_by_cached_key len {len}");
            let (mut a, mut b) = (v.clone(), v);
            a.sort();
            b.sort_dyn();
            assert_eq!(a, b, "sort len {len}");
        }
    }

    /// Class (dist-room DS-3): `collect_btree` builds another map than `collect::<BTreeMap<_, _>>()` (a duplicate key keeps another
    /// value, an order differs). Variants: lengths 0-1000 with many duplicates, keys that are strings, numbers and borrowed strings.
    #[test]
    fn class_collect_btree_equals_from_iter() {
        use super::CollectBTree;
        use std::collections::BTreeMap;
        let mut seed = 11;
        for len in [0usize, 1, 2, 3, 9, 33, 128, 1000] {
            let v: Vec<(u64, usize)> = (0..len).map(|i| (lcg(&mut seed) % 13, i)).collect();
            let a: BTreeMap<u64, usize> = v.iter().copied().collect();
            assert_eq!(a, v.iter().copied().collect_btree(), "u64 len {len}");
            let s: Vec<(String, String)> = v
                .iter()
                .map(|(k, i)| (format!("k{k}"), format!("v{i}")))
                .collect();
            let a: BTreeMap<String, String> = s.iter().cloned().collect();
            let b = s.iter().cloned().collect_btree();
            assert_eq!(a, b, "String len {len}");
            assert_eq!(a.iter().collect::<Vec<_>>(), b.iter().collect::<Vec<_>>());
            let a: BTreeMap<&str, &str> = s.iter().map(|(k, x)| (k.as_str(), x.as_str())).collect();
            assert_eq!(
                a,
                s.iter().map(|(k, x)| (k.as_str(), x.as_str())).collect_btree(),
                "&str len {len}"
            );
        }
        // near miss: the last value of a duplicate key wins, not the first
        let m = [("a", 1), ("b", 2), ("a", 3)].into_iter().collect_btree();
        assert_eq!(m.get("a"), Some(&3));
    }
}
