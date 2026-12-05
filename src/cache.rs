//! A small, bounded cache of recently used values (documents.py's `_DOC_CACHE`, trees.py's
//! `_DIR_CACHE`). Linear lookups: it holds a few dozen entries at most.

use std::collections::VecDeque;

/// At most `cap` entries; the least recently used goes first. A stale entry is never served
/// as long as the key carries what changes it (a file's modification time and length).
#[derive(Debug)]
pub struct Lru<K, V> {
    cap: usize,
    /// Most recently used last.
    items: VecDeque<(K, V)>,
}

impl<K: PartialEq, V: Clone> Lru<K, V> {
    pub const fn new(cap: usize) -> Self {
        Lru {
            cap,
            items: VecDeque::new(),
        }
    }

    /// The value for `key`, which becomes the most recently used.
    pub fn get(&mut self, key: &K) -> Option<V> {
        let i = self.items.iter().position(|(k, _)| k == key)?;
        let item = self.items.remove(i)?;
        let value = item.1.clone();
        self.items.push_back(item);
        Some(value)
    }

    pub fn put(&mut self, key: K, value: V) {
        self.items.retain(|(k, _)| *k != key);
        while self.items.len() >= self.cap.max(1) {
            self.items.pop_front();
        }
        self.items.push_back((key, value));
    }

    /// Drops every entry whose key fails `keep`.
    pub fn retain(&mut self, mut keep: impl FnMut(&K) -> bool) {
        self.items.retain(|(k, _)| keep(k));
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_misses_and_drops_the_least_recently_used() {
        let mut lru = Lru::new(2);
        assert_eq!(lru.get(&1), None);
        lru.put(1, "a");
        lru.put(2, "b");
        assert_eq!(lru.get(&1), Some("a"));
        // 2 is now the least recently used.
        lru.put(3, "c");
        assert_eq!((lru.get(&2), lru.len()), (None, 2));
        assert_eq!((lru.get(&1), lru.get(&3)), (Some("a"), Some("c")));
        // The same key again replaces, never duplicates.
        lru.put(3, "d");
        assert_eq!((lru.get(&3), lru.len()), (Some("d"), 2));
        lru.retain(|k| *k != 3);
        assert_eq!((lru.get(&3), lru.len()), (None, 1));
    }

    #[test]
    fn a_zero_bound_still_holds_one() {
        let mut lru = Lru::new(0);
        lru.put(1, 1);
        lru.put(2, 2);
        assert_eq!((lru.get(&1), lru.get(&2)), (None, Some(2)));
        assert!(!lru.is_empty());
    }
}
