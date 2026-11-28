//! Office conversion state, cache limits, and failure classification.

use std::collections::BTreeMap;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::json;

use crate::units::u164a::store::DocumentFileBytes;

/// Retained Office conversion cache limits.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct OfficeLimits {
    pub max_cached_entries: usize,
    pub max_cached_bytes: usize,
    pub max_pending: usize,
    pub max_readers: usize,
}

pub const OFFICE_DEFAULTS: OfficeLimits = OfficeLimits {
    max_cached_entries: 8,
    max_cached_bytes: 64 * 1024 * 1024,
    max_pending: 8,
    max_readers: 32,
};

/// PDF bytes and conversion metadata owned by Office preview.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct OfficeFileBytes {
    #[serde(flatten)]
    pub file: DocumentFileBytes,
    #[serde(default)]
    pub missing_fonts: Vec<String>,
    #[serde(default)]
    pub generation: String,
}

/// One requested source revision and its settled preview.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct OfficeView {
    pub revision: u64,
    pub file: Option<OfficeFileBytes>,
    pub failure: Option<OfficeFailure>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct OfficeFailure {
    pub code: String,
    pub message: String,
}

/// Office-owned content isolated by tab identity.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct OfficeState {
    pub by_tab: BTreeMap<String, OfficeView>,
}

impl OfficeState {
    pub fn loading(&mut self, tab: &str, revision: u64) {
        self.by_tab.insert(
            tab.into(),
            OfficeView {
                revision,
                file: None,
                failure: None,
            },
        );
    }

    pub fn complete(&mut self, tab: &str, revision: u64, file: OfficeFileBytes) {
        self.by_tab.insert(
            tab.into(),
            OfficeView {
                revision,
                file: Some(file),
                failure: None,
            },
        );
    }

    pub fn failed(&mut self, tab: &str, revision: u64, failure: OfficeFailure) {
        self.by_tab.insert(
            tab.into(),
            OfficeView {
                revision,
                file: None,
                failure: Some(failure),
            },
        );
    }

    pub fn forget(&mut self, tab: &str) {
        self.by_tab.remove(tab);
    }
}

/// Map Host conversion failure reasons to Office locale keys.
pub fn conversion_error_key(code: &str) -> &'static str {
    match code {
        "input-too-large" | "output-too-large" => "tooLarge",
        "invalid-document" | "unsupported-format" => "invalid",
        "timeout" => "timeout",
        "unavailable" => "unavailable",
        "busy" => "busy",
        "source-changed" => "changed",
        _ => "failed",
    }
}

/// Insertion-ordered bounded cache for completed conversions. Concurrency and
/// cancellation belong to the Host integration adapter; this owner implements
/// the exact successful-result retention policy.
#[derive(Clone, Debug, Default)]
pub struct OfficeResultCache {
    entries: BTreeMap<String, OfficeFileBytes>,
    order: std::collections::VecDeque<String>,
    bytes: usize,
    max_entries: usize,
    max_bytes: usize,
}

impl OfficeResultCache {
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            entries: BTreeMap::new(),
            order: std::collections::VecDeque::new(),
            bytes: 0,
            max_entries,
            max_bytes,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Look up and promote one completed result.
    pub fn get(&mut self, key: &str) -> Option<&OfficeFileBytes> {
        if !self.entries.contains_key(key) {
            return None;
        }
        self.order.retain(|existing| existing != key);
        self.order.push_back(key.into());
        self.entries.get(key)
    }

    /// Retain a successful conversion unless the item alone exceeds max bytes.
    pub fn retain(&mut self, key: String, result: OfficeFileBytes) {
        let size = result.file.data.len();
        if let Some(previous) = self.entries.remove(&key) {
            self.bytes -= previous.file.data.len();
            self.order.retain(|existing| existing != &key);
        }
        if size > self.max_bytes {
            return;
        }
        while self.entries.len() >= self.max_entries || self.bytes + size > self.max_bytes {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(previous) = self.entries.remove(&oldest) {
                self.bytes -= previous.file.data.len();
            }
        }
        self.bytes += size;
        self.entries.insert(key.clone(), result);
        self.order.push_back(key);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.bytes = 0;
    }
}

/// Cache identity for authorized fresh source bytes. Renderer generation,
/// Session, absolute path, and version all participate exactly as in the TS key.
pub fn office_cache_key(
    generation: &str,
    session_id: &str,
    absolute_path: &str,
    version: &str,
) -> String {
    json!([generation, session_id, absolute_path, version]).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(bytes: usize) -> OfficeFileBytes {
        OfficeFileBytes {
            file: DocumentFileBytes {
                data: vec![0; bytes],
                version: "v".into(),
                absolute_path: "/x".into(),
            },
            missing_fonts: vec![],
            generation: "g".into(),
        }
    }

    #[test]
    fn conversion_reasons_map_to_locale_keys() {
        assert_eq!(conversion_error_key("input-too-large"), "tooLarge");
        assert_eq!(conversion_error_key("source-changed"), "changed");
        assert_eq!(conversion_error_key("unknown"), "failed");
    }

    #[test]
    fn cache_evicts_lru_by_count_and_bytes_and_promotes_hits() {
        let mut cache = OfficeResultCache::new(2, 10);
        cache.retain("a".into(), file(5));
        cache.retain("b".into(), file(5));
        assert!(cache.get("a").is_some());
        cache.retain("c".into(), file(5));
        assert!(cache.entries.get("a").is_some());
        assert!(cache.entries.get("b").is_none());
        cache.retain("huge".into(), file(11));
        assert!(cache.entries.get("huge").is_none());
        assert_eq!(cache.bytes(), 10);
    }

    #[test]
    fn office_store_keeps_only_latest_revision_shape() {
        let mut state = OfficeState::default();
        state.loading("tab", 2);
        state.failed(
            "tab",
            2,
            OfficeFailure {
                code: "x".into(),
                message: "failed".into(),
            },
        );
        assert_eq!(state.by_tab["tab"].revision, 2);
        assert!(state.by_tab["tab"].failure.is_some());
        state.forget("tab");
        assert!(state.by_tab.is_empty());
    }
}
