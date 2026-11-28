//! Review reads of change requests kept in memory: the review threads and the
//! viewed marks, transcribed from
//! `packages/experimental/client-ui-forge/src/review-cache.ts`. The changes
//! view reads them from the code host again only after the version they were
//! read at changes, the kept read reaches its age limit, or a write drops it.

use std::collections::HashMap;

use dsh_prelude::serde::Serialize;

/// Canonical identity of a change request. Mirror of the forge vocabulary's
/// branded `ChangeRequestKey` — a string opaque to the cache.
pub type ChangeRequestKey = String;

struct Entry<T> {
    /// What the read was made at: the head commit and update time of review
    /// threads, the head commit of viewed marks.
    version: String,
    read: T,
    /// Epoch milliseconds of the read.
    read_at: u64,
    /// UTF-8 size of the read as JSON.
    bytes: usize,
}

/// Insertion-ordered storage mirroring the JavaScript `Map` iteration order
/// the oracle evicts by: least recently read first.
struct Ordered<T> {
    order: Vec<ChangeRequestKey>,
    entries: HashMap<ChangeRequestKey, Entry<T>>,
}

impl<T> Ordered<T> {
    fn new() -> Self {
        Self {
            order: Vec::new(),
            entries: HashMap::new(),
        }
    }

    fn remove(&mut self, key: &ChangeRequestKey) -> Option<Entry<T>> {
        if let Some(entry) = self.entries.remove(key) {
            self.order.retain(|item| item != key);
            Some(entry)
        } else {
            None
        }
    }

    fn push(&mut self, key: ChangeRequestKey, entry: Entry<T>) {
        self.order.retain(|item| item != &key);
        self.order.push(key.clone());
        self.entries.insert(key, entry);
    }
}

/// One read of one kind per change request, bounded by age and by the total
/// UTF-8 size of the kept reads as JSON; the least recently read change
/// request leaves first. A read that started before a drop or an amendment of
/// any change request is not kept, so a read made before a write never
/// replaces what the write left.
pub struct ReviewCache<T> {
    entries: Ordered<T>,
    bytes: usize,
    /// Number of drops and amendments so far.
    writes: u64,
    max_bytes: usize,
    max_age_ms: u64,
}

impl<T: Serialize + Clone> ReviewCache<T> {
    /// * `max_bytes` — most UTF-8 bytes kept together; a larger read is not kept.
    /// * `max_age_ms` — age in milliseconds at which a kept read is no longer
    ///   returned.
    pub fn new(max_bytes: usize, max_age_ms: u64) -> Self {
        Self {
            entries: Ordered::new(),
            bytes: 0,
            writes: 0,
            max_bytes,
            max_age_ms,
        }
    }

    /// Read what is kept for a change request at a version while it is younger
    /// than the age limit, marking it the most recently read.
    ///
    /// Returns the kept read, or `None` when none is kept at that version or
    /// it reached the age limit.
    pub fn get(&mut self, key: &ChangeRequestKey, version: &str, now: u64) -> Option<&T> {
        let entry = self.entries.entries.get(key)?;
        if entry.version != version || now.saturating_sub(entry.read_at) >= self.max_age_ms {
            return None;
        }
        self.entries.order.retain(|item| item != key);
        self.entries.order.push(key.clone());
        self.entries.entries.get(key).map(|entry| &entry.read)
    }

    /// Name the cache's state when a read starts, for [`ReviewCache::set`].
    pub fn token(&self) -> u64 {
        self.writes
    }

    /// Keep a read in place of the change request's earlier one, then drop the
    /// least recently read change requests until the rest fit within
    /// `max_bytes`. A read whose token a drop or an amendment outdated is not
    /// kept.
    pub fn set(
        &mut self,
        key: ChangeRequestKey,
        version: String,
        read: T,
        read_at: u64,
        token: u64,
    ) {
        if token != self.writes {
            return;
        }
        self.keep(key, version, read, read_at);
    }

    /// Forget the read kept for a change request, and every read in flight,
    /// after a write changed it.
    pub fn drop(&mut self, key: &ChangeRequestKey) {
        self.writes += 1;
        self.forget(key);
    }

    /// Apply a write whose effect on the read is known: a read kept at
    /// `version` becomes `change(read)` and keeps its age, and one kept at
    /// another version is forgotten. Reads in flight are not kept, as after a
    /// drop.
    pub fn amend(&mut self, key: &ChangeRequestKey, version: &str, change: impl FnOnce(&T) -> T) {
        self.writes += 1;
        if self.entries.entries.get(key).is_none() {
            return;
        }
        let same_version = self.entries.entries[key].version == version;
        if same_version {
            let entry = self.entries.entries.remove(key).unwrap();
            self.bytes -= entry.bytes;
            self.entries.order.retain(|item| item != key);
            let read = change(&entry.read);
            self.keep(key.clone(), version.to_owned(), read, entry.read_at);
        } else {
            self.forget(key);
        }
    }

    fn keep(&mut self, key: ChangeRequestKey, version: String, read: T, read_at: u64) {
        self.forget(&key);
        let bytes = match dsh_prelude::serde_json::to_string(&read) {
            Ok(json) => json.len(),
            // A read that cannot serialize cannot be byte-bounded; as a
            // serialization failure is impossible for well-formed reads, keep
            // it uncounted rather than dropping user data.
            Err(_) => 0,
        };
        if bytes > self.max_bytes {
            return;
        }
        self.entries.push(
            key,
            Entry {
                version,
                read,
                read_at,
                bytes,
            },
        );
        self.bytes += bytes;
        while self.bytes > self.max_bytes {
            match self.entries.order.first().cloned() {
                Some(oldest) => {
                    if let Some(entry) = self.entries.remove(&oldest) {
                        self.bytes -= entry.bytes;
                    }
                }
                None => break,
            }
        }
    }

    fn forget(&mut self, key: &ChangeRequestKey) {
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

    #[test]
    fn read_within_age() {
        let mut cache: ReviewCache<String> = ReviewCache::new(1000, 100);
        let token = cache.token();
        cache.set(key("a"), "v".into(), "read".to_owned(), 10, token);
        assert_eq!(
            cache.get(&key("a"), "v", 20).map(String::as_str),
            Some("read")
        );
        assert_eq!(cache.get(&key("a"), "v", 110), None);
        assert_eq!(cache.get(&key("a"), "other", 20), None);
    }

    #[test]
    fn stale_token_is_not_kept() {
        let mut cache: ReviewCache<String> = ReviewCache::new(1000, 1000);
        let token = cache.token();
        cache.drop(&key("unrelated"));
        cache.set(key("a"), "v".into(), "read".to_owned(), 0, token);
        assert!(cache.get(&key("a"), "v", 1).is_none());
    }

    #[test]
    fn amend_rewrites_same_version() {
        let mut cache: ReviewCache<String> = ReviewCache::new(1000, 1000);
        let token = cache.token();
        cache.set(key("a"), "v".into(), "before".to_owned(), 0, token);
        cache.amend(&key("a"), "v", |read| format!("{read}:after"));
        assert_eq!(
            cache.get(&key("a"), "v", 1).map(String::as_str),
            Some("before:after")
        );
    }

    #[test]
    fn amend_forgets_other_versions() {
        let mut cache: ReviewCache<String> = ReviewCache::new(1000, 1000);
        let token = cache.token();
        cache.set(key("a"), "v".into(), "before".to_owned(), 0, token);
        cache.amend(&key("a"), "newer", |read| read.clone());
        assert!(cache.get(&key("a"), "v", 1).is_none());
    }

    #[test]
    fn least_recently_read_leaves_first() {
        // "aa" serializes to 4 bytes as JSON; "bb" and "cc" alike.
        let mut cache: ReviewCache<String> = ReviewCache::new(9, 1000);
        let token = cache.token();
        cache.set(key("a"), "v".into(), "aa".to_owned(), 0, token);
        cache.set(key("b"), "v".into(), "bb".to_owned(), 0, token);
        // Read `a`; `b` is now the least recently read.
        assert!(cache.get(&key("a"), "v", 1).is_some());
        cache.set(key("c"), "v".into(), "cc".to_owned(), 1, token);
        assert!(cache.get(&key("b"), "v", 2).is_none());
        assert!(cache.get(&key("a"), "v", 2).is_some());
        assert!(cache.get(&key("c"), "v", 2).is_some());
    }

    #[test]
    fn oversized_is_not_kept() {
        let mut cache: ReviewCache<String> = ReviewCache::new(3, 1000);
        let token = cache.token();
        cache.set(key("a"), "v".into(), "aa".to_owned(), 0, token);
        // `"aa"` is 4 bytes as JSON, over the 3-byte bound.
        assert!(cache.get(&key("a"), "v", 1).is_none());
    }
}
