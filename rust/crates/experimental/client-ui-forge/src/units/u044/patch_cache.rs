//! LRU memory cache of change-request patches and their repository attributes.

use std::collections::HashMap;

use super::types::ChangeRequestKey;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CachedPatch {
    pub patch: String,
    pub attributes: String,
}

struct Entry {
    version: String,
    value: CachedPatch,
    bytes: usize,
}

/// One patch per change request, bounded by total UTF-8 bytes, least recently read first out.
pub struct PatchCache {
    entries: HashMap<ChangeRequestKey, Entry>,
    order: Vec<ChangeRequestKey>,
    bytes: usize,
    max_bytes: usize,
}

impl PatchCache {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: Vec::new(),
            bytes: 0,
            max_bytes,
        }
    }
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Read a patch at `version`, marking it most recently read.
    pub fn get(&mut self, key: &str, version: &str) -> Option<&CachedPatch> {
        if self
            .entries
            .get(key)
            .is_none_or(|entry| entry.version != version)
        {
            return None;
        }
        self.touch(key);
        self.entries.get(key).map(|entry| &entry.value)
    }

    /// Keep a patch, dropping least-recently-read entries until the cache fits.
    pub fn set(&mut self, key: ChangeRequestKey, version: String, value: CachedPatch) {
        self.remove(&key);
        let bytes = value.patch.len() + value.attributes.len();
        if bytes > self.max_bytes {
            return;
        }
        self.entries.insert(
            key.clone(),
            Entry {
                version,
                value,
                bytes,
            },
        );
        self.order.push(key);
        self.bytes += bytes;
        while self.bytes > self.max_bytes {
            let Some(oldest) = self.order.first().cloned() else {
                break;
            };
            self.remove(&oldest);
        }
    }

    fn touch(&mut self, key: &str) {
        self.order.retain(|item| item != key);
        self.order.push(key.to_string());
    }

    fn remove(&mut self, key: &str) {
        if let Some(entry) = self.entries.remove(key) {
            self.bytes -= entry.bytes
        }
        self.order.retain(|item| item != key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn evicts_lru_and_requires_version() {
        let mut c = PatchCache::new(4);
        c.set(
            "a".into(),
            "1".into(),
            CachedPatch {
                patch: "ab".into(),
                attributes: String::new(),
            },
        );
        c.set(
            "b".into(),
            "1".into(),
            CachedPatch {
                patch: "cd".into(),
                attributes: String::new(),
            },
        );
        assert!(c.get("a", "1").is_some());
        c.set(
            "c".into(),
            "1".into(),
            CachedPatch {
                patch: "ef".into(),
                attributes: String::new(),
            },
        );
        assert!(c.get("b", "1").is_none());
        assert!(c.get("a", "2").is_none());
    }
}
