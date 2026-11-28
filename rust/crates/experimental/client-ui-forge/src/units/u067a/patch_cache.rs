//! Change request patches kept in memory with the repository attributes read
//! beside them, transcribed from
//! `packages/experimental/client-ui-forge/src/patch-cache.ts`. The changes view
//! reads neither from the code host again while a change request keeps its
//! head commit and base branch.

use std::collections::HashMap;

/// Canonical identity of a change request. Mirror of the forge vocabulary's
/// branded `ChangeRequestKey` — a string opaque to the cache.
pub type ChangeRequestKey = String;

/// One change request's patch and the root `.gitattributes` text at its head
/// commit, empty without one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedPatch {
    pub patch: String,
    pub attributes: String,
}

struct Entry {
    /// Head commit and base branch the patch was read at.
    version: String,
    value: CachedPatch,
    /// UTF-8 size of the patch and the attributes.
    bytes: usize,
}

/// Insertion-ordered map with the least recently read entry first, mirroring
/// the JavaScript `Map` iteration order the oracle evicts by.
struct Ordered {
    order: Vec<ChangeRequestKey>,
    entries: HashMap<ChangeRequestKey, Entry>,
}

impl Ordered {
    fn new() -> Self {
        Self {
            order: Vec::new(),
            entries: HashMap::new(),
        }
    }

    fn remove(&mut self, key: &ChangeRequestKey) -> Option<Entry> {
        if let Some(entry) = self.entries.remove(key) {
            self.order.retain(|item| item != key);
            Some(entry)
        } else {
            None
        }
    }

    /// Insert or refresh an entry as the most recently read.
    fn push(&mut self, key: ChangeRequestKey, entry: Entry) {
        self.order.retain(|item| item != &key);
        self.order.push(key.clone());
        self.entries.insert(key, entry);
    }

    fn oldest_key(&self) -> Option<ChangeRequestKey> {
        self.order.first().cloned()
    }
}

/// One patch per change request, bounded by the total UTF-8 size of the kept
/// patches and their attributes; the least recently read patch leaves first.
pub struct PatchCache {
    entries: Ordered,
    bytes: usize,
    max_bytes: usize,
}

impl PatchCache {
    /// `max_bytes` — most UTF-8 bytes kept together; a larger patch is not kept.
    pub fn new(max_bytes: usize) -> Self {
        Self {
            entries: Ordered::new(),
            bytes: 0,
            max_bytes,
        }
    }

    /// Read the patch kept for a change request at a version, marking it the
    /// most recently read.
    ///
    /// * `key` — the change request.
    /// * `version` — head commit and base branch the reader needs.
    ///
    /// Returns the patch and its attributes, or `None` when none is kept at
    /// that version.
    pub fn get(&mut self, key: &ChangeRequestKey, version: &str) -> Option<&CachedPatch> {
        let entry = self.entries.entries.get(key)?;
        if entry.version != version {
            return None;
        }
        // Refresh recency: move the key to the back.
        self.entries.order.retain(|item| item != key);
        self.entries.order.push(key.clone());
        self.entries.entries.get(key).map(|entry| &entry.value)
    }

    /// Keep a patch in place of the change request's earlier one, then drop
    /// the least recently read patches until the rest fit within `max_bytes`.
    pub fn set(&mut self, key: ChangeRequestKey, version: String, value: CachedPatch) {
        self.remove(&key);
        let bytes = value.patch.len() + value.attributes.len();
        if bytes > self.max_bytes {
            return;
        }
        self.entries.push(
            key,
            Entry {
                version,
                value,
                bytes,
            },
        );
        self.bytes += bytes;
        while self.bytes > self.max_bytes {
            match self.entries.oldest_key() {
                Some(oldest) => self.remove(&oldest),
                None => break,
            }
        }
    }

    fn remove(&mut self, key: &ChangeRequestKey) {
        if let Some(entry) = self.entries.remove(key) {
            self.bytes -= entry.bytes;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: &str) -> ChangeRequestKey {
        name.to_owned()
    }

    fn patch(size: usize) -> CachedPatch {
        CachedPatch {
            patch: "x".repeat(size),
            attributes: String::new(),
        }
    }

    #[test]
    fn version_must_match() {
        let mut cache = PatchCache::new(100);
        cache.set(key("a"), "v1".into(), patch(10));
        assert!(cache.get(&key("a"), "v2").is_none());
        assert!(cache.get(&key("a"), "v1").is_some());
    }

    #[test]
    fn oversized_is_not_kept() {
        let mut cache = PatchCache::new(10);
        cache.set(key("a"), "v1".into(), patch(11));
        assert!(cache.get(&key("a"), "v1").is_none());
    }

    #[test]
    fn least_recently_read_leaves_first() {
        let mut cache = PatchCache::new(20);
        cache.set(key("a"), "v".into(), patch(10));
        cache.set(key("b"), "v".into(), patch(10));
        // Read `a`, making `b` the least recently read.
        assert!(cache.get(&key("a"), "v").is_some());
        cache.set(key("c"), "v".into(), patch(10));
        assert!(cache.get(&key("b"), "v").is_none());
        assert!(cache.get(&key("a"), "v").is_some());
        assert!(cache.get(&key("c"), "v").is_some());
    }

    #[test]
    fn replacement_drops_earlier_bytes() {
        let mut cache = PatchCache::new(15);
        cache.set(key("a"), "v".into(), patch(10));
        cache.set(key("a"), "v".into(), patch(12));
        assert_eq!(cache.bytes, 12);
    }

    #[test]
    fn utf8_size_counts_bytes() {
        let mut cache = PatchCache::new(4);
        // 'é' is two UTF-8 bytes, as Buffer.byteLength counts.
        cache.set(
            key("a"),
            "v".into(),
            CachedPatch {
                patch: "é".to_owned(),
                attributes: "é".to_owned(),
            },
        );
        assert!(cache.get(&key("a"), "v").is_some());
        cache.set(key("b"), "v".into(), patch(1));
        // 4 + 1 > 4: the oldest leaves.
        assert!(cache.get(&key("a"), "v").is_none());
    }
}
