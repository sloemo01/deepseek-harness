//! Age- and byte-bounded cache of review reads with write invalidation tokens.

use std::collections::HashMap;

use serde::Serialize;

struct Entry<T> {
    version: String,
    read: T,
    read_at: u64,
    bytes: usize,
}

/// One read of one kind per change request; least recently read leaves first.
pub struct ReviewCache<T> {
    entries: HashMap<String, Entry<T>>,
    order: Vec<String>,
    bytes: usize,
    writes: u64,
    max_bytes: usize,
    max_age_ms: u64,
}

impl<T: Serialize + Clone> ReviewCache<T> {
    pub fn new(max_bytes: usize, max_age_ms: u64) -> Self {
        Self {
            entries: HashMap::new(),
            order: Vec::new(),
            bytes: 0,
            writes: 0,
            max_bytes,
            max_age_ms,
        }
    }

    pub fn get(&mut self, key: &str, version: &str, now: u64) -> Option<&T> {
        let valid = self.entries.get(key).is_some_and(|entry| {
            entry.version == version && now.saturating_sub(entry.read_at) < self.max_age_ms
        });
        if !valid {
            return None;
        }
        self.touch(key);
        self.entries.get(key).map(|entry| &entry.read)
    }

    /// Name cache state when a read starts.
    pub fn token(&self) -> u64 {
        self.writes
    }

    /// Keep a read unless a write invalidated its start token.
    pub fn set(&mut self, key: &str, version: &str, read: T, read_at: u64, token: u64) {
        if token == self.writes {
            self.keep(key, version, read, read_at)
        }
    }

    /// Forget a key and invalidate every read in flight after a write.
    pub fn drop(&mut self, key: &str) {
        self.writes += 1;
        self.forget(key);
    }

    /// Amend a same-version read; forget other versions and invalidate in-flight reads.
    pub fn amend(&mut self, key: &str, version: &str, change: impl FnOnce(&T) -> T) {
        self.writes += 1;
        let Some(entry) = self.entries.get(key) else {
            return;
        };
        if entry.version == version {
            let read_at = entry.read_at;
            let next = change(&entry.read);
            self.keep(key, version, next, read_at);
        } else {
            self.forget(key)
        }
    }

    fn keep(&mut self, key: &str, version: &str, read: T, read_at: u64) {
        self.forget(key);
        let bytes = serde_json::to_string(&read).map_or(usize::MAX, |json| json.len());
        if bytes > self.max_bytes {
            return;
        }
        self.entries.insert(
            key.to_string(),
            Entry {
                version: version.to_string(),
                read,
                read_at,
                bytes,
            },
        );
        self.order.push(key.to_string());
        self.bytes += bytes;
        while self.bytes > self.max_bytes {
            let Some(oldest) = self.order.first().cloned() else {
                break;
            };
            if let Some(entry) = self.entries.remove(&oldest) {
                self.bytes -= entry.bytes
            }
            self.order.retain(|key| key != &oldest);
        }
    }

    fn forget(&mut self, key: &str) {
        if let Some(entry) = self.entries.remove(key) {
            self.bytes -= entry.bytes
        }
        self.order.retain(|item| item != key);
    }

    fn touch(&mut self, key: &str) {
        self.order.retain(|item| item != key);
        self.order.push(key.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn token_invalidation_and_age() {
        let mut c = ReviewCache::new(1024, 10);
        let t = c.token();
        c.set("a", "v", &1, 0, t);
        assert_eq!(c.get("a", "v", 9), Some(&&1));
        assert_eq!(c.get("a", "v", 10), None);
        let t = c.token();
        c.drop("a");
        c.set("a", "v", &2, 0, t);
        assert_eq!(c.get("a", "v", 0), None);
    }
}
