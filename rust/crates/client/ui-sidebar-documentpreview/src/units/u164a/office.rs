//! Office conversion state, cache limits, and failure classification.

use std::collections::{BTreeMap, HashMap};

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

/// One in-flight conversion shared by all concurrent readers of the same
/// generation/session/path/version identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingOfficeConversion {
    pub key: String,
    pub readers: u32,
    pub foreground: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum OfficeRequestDecision {
    Hit(OfficeFileBytes),
    StartConversion { foreground: bool },
    JoinPending,
    Queued,
    Busy,
}

/// Lifecycle owner for shared conversion work. Transport/converter execution is
/// integration code; this coordinator owns exact keying, request sharing,
/// reader/pending bounds, freshness keys, completion publication, and failure
/// cleanup. A caller cancelling its interest never cancels another reader's
/// conversion because cancellation is only a reader-count decrement.
#[derive(Clone, Debug)]
pub struct OfficeConversionCoordinator {
    pub cache: OfficeResultCache,
    pending: HashMap<String, PendingOfficeConversion>,
    queued: HashMap<String, PendingOfficeConversion>,
    generation: u64,
    limits: OfficeLimits,
}

impl OfficeConversionCoordinator {
    pub fn new(limits: OfficeLimits) -> Self {
        Self {
            cache: OfficeResultCache::new(limits.max_cached_entries, limits.max_cached_bytes),
            pending: HashMap::new(),
            queued: HashMap::new(),
            generation: 0,
            limits,
        }
    }

    pub fn bump_generation(&mut self) -> u64 {
        self.generation += 1;
        self.pending.clear();
        self.queued.clear();
        self.generation
    }

    pub fn key(&self, session_id: &str, absolute_path: &str, version: &str) -> String {
        office_cache_key(
            &self.generation.to_string(),
            session_id,
            absolute_path,
            version,
        )
    }

    pub fn request(&mut self, key: &str, foreground: bool) -> OfficeRequestDecision {
        if let Some(hit) = self.cache.get(key) {
            return OfficeRequestDecision::Hit(hit.clone());
        }
        if self.pending.contains_key(key) {
            if let Some(pending) = self.pending.get_mut(key) {
                pending.readers += 1;
                pending.foreground |= foreground;
            }
            return OfficeRequestDecision::JoinPending;
        }
        if self.pending.len() >= self.limits.max_pending as usize {
            if self.queued.len() >= self.limits.max_pending as usize {
                return OfficeRequestDecision::Busy;
            }
            self.queued.insert(
                key.to_owned(),
                PendingOfficeConversion {
                    key: key.to_owned(),
                    readers: 1,
                    foreground,
                },
            );
            return OfficeRequestDecision::Queued;
        }
        self.pending.insert(
            key.to_owned(),
            PendingOfficeConversion {
                key: key.to_owned(),
                readers: 1,
                foreground,
            },
        );
        OfficeRequestDecision::StartConversion { foreground }
    }

    /// A reader's cancellation reduces interest but never removes the shared
    /// conversion while another reader remains.
    pub fn cancel_reader(&mut self, key: &str) -> bool {
        for collection in [&mut self.pending, &mut self.queued] {
            if let Some(pending) = collection.get_mut(key) {
                pending.readers = pending.readers.saturating_sub(1);
                if pending.readers == 0 {
                    collection.remove(key);
                    return true;
                }
                return false;
            }
        }
        false
    }

    /// Complete a conversion, publish it to the byte/count-bounded result
    /// cache, and promote one queued request for the same key if present.
    pub fn complete(&mut self, key: &str, bytes: OfficeFileBytes) -> Option<OfficeRequestDecision> {
        self.pending.remove(key);
        self.cache.retain(key.to_owned(), bytes);
        if let Some(mut queued) = self.queued.remove(key) {
            if self.pending.len() < self.limits.max_pending as usize {
                queued.readers = queued.readers.max(1);
                let foreground = queued.foreground;
                self.pending.insert(key.to_owned(), queued);
                return Some(OfficeRequestDecision::StartConversion { foreground });
            }
        }
        None
    }

    pub fn fail(&mut self, key: &str) {
        self.pending.remove(key);
        self.queued.remove(key);
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    pub fn queued_count(&self) -> usize {
        self.queued.len()
    }

    /// Exact foreground/background admission bound. Foreground work uses the
    /// smaller pending budget first; background conversion may use spare reader
    /// capacity but never displaces foreground ownership.
    pub fn readers_available(&self, foreground: bool) -> bool {
        let readers: u32 = self.pending.values().map(|pending| pending.readers).sum();
        let limit = if foreground {
            self.limits.max_readers
        } else {
            self.limits.max_readers.saturating_sub(1)
        };
        readers < limit as u32
    }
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

    #[test]
    fn conversion_requests_share_pending_and_cancellation_nearest_owner_only() {
        let mut office = OfficeConversionCoordinator::new(OfficeLimits {
            max_cached_entries: 2,
            max_cached_bytes: 1024,
            max_pending: 1,
            max_readers: 4,
        });
        let key = office.key("s", "/x.docx", "1");
        assert_eq!(
            office.request(&key, true),
            OfficeRequestDecision::StartConversion { foreground: true }
        );
        assert_eq!(
            office.request(&key, false),
            OfficeRequestDecision::JoinPending
        );
        assert_eq!(
            office.request(&key, false),
            OfficeRequestDecision::JoinPending
        );
        assert!(!office.cancel_reader(&key));
        assert!(!office.cancel_reader(&key));
        assert!(office.cancel_reader(&key));
        assert_eq!(office.pending_count(), 0);
    }

    #[test]
    fn completion_publishes_cache_and_generation_drops_pending_work() {
        let mut office = OfficeConversionCoordinator::new(OFFICE_DEFAULTS);
        let key = office.key("s", "/x.docx", "1");
        office.request(&key, true);
        office.complete(&key, file(3));
        assert_eq!(
            office.request(&key, true),
            OfficeRequestDecision::Hit(file(3))
        );
        let newer = office.key("s", "/x.docx", "2");
        office.request(&newer, true);
        office.bump_generation();
        assert_eq!(office.pending_count(), 0);
    }
}
