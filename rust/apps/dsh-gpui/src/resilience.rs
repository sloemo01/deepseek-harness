//! Renderer residency and input backpressure policy.
//!
//! These types own only the shell's in-memory window. Durable history, older
//! page loading, terminal screen paging, and session-request eviction belong
//! to their backend/controller owners; this module gives the integrated shell
//! a strict local ceiling instead of retaining every decoded row forever.

use std::collections::VecDeque;

/// Production shell residency budget. Counts complement bytes because many
/// small rows still carry per-row layout and element state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResidencyLimits {
    pub max_items: usize,
    pub max_bytes: usize,
    pub max_item_bytes: usize,
}

impl Default for ResidencyLimits {
    fn default() -> Self {
        Self {
            max_items: 256,
            max_bytes: 1024 * 1024,
            max_item_bytes: 64 * 1024,
        }
    }
}

#[derive(Debug)]
struct Entry<T> {
    value: T,
    bytes: usize,
}

/// Exact eviction facts for diagnostics and for a backend paging owner that
/// can restore older rows from durable history.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EvictionStats {
    pub items: usize,
    pub bytes: usize,
}

/// A strict tail-resident window. Values must already satisfy the per-item
/// byte limit; callers either chunk larger values or keep them in durable
/// storage and page them in separately.
pub struct BoundedResidentHistory<T> {
    limits: ResidencyLimits,
    entries: VecDeque<Entry<T>>,
    bytes: usize,
    evicted: EvictionStats,
}

impl<T> BoundedResidentHistory<T> {
    pub fn new(limits: ResidencyLimits) -> Self {
        assert!(limits.max_items > 0, "resident history requires items");
        assert!(limits.max_bytes > 0, "resident history requires bytes");
        assert!(
            limits.max_item_bytes <= limits.max_bytes,
            "one item must fit the resident budget"
        );
        Self {
            limits,
            entries: VecDeque::new(),
            bytes: 0,
            evicted: EvictionStats::default(),
        }
    }

    /// Append one item, evicting the oldest resident items first. The item
    /// size is caller-supplied so payloads can include their exact wire or
    /// decoded byte cost rather than a proxy character count.
    pub fn push(&mut self, value: T, bytes: usize) {
        assert!(
            bytes <= self.limits.max_item_bytes,
            "history item exceeds the per-item byte budget"
        );
        while self.entries.len() >= self.limits.max_items
            || self.bytes + bytes > self.limits.max_bytes
        {
            let Some(head) = self.entries.pop_front() else {
                break;
            };
            self.bytes -= head.bytes;
            self.evicted.items += 1;
            self.evicted.bytes += head.bytes;
        }
        self.bytes += bytes;
        self.entries.push_back(Entry { value, bytes });
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
        self.evicted = EvictionStats::default();
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.entries.iter().map(|entry| &entry.value)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn resident_bytes(&self) -> usize {
        self.bytes
    }

    pub fn max_item_bytes(&self) -> usize {
        self.limits.max_item_bytes
    }

    pub fn evicted(&self) -> EvictionStats {
        self.evicted
    }
}

/// Append UTF-8 input under a byte budget without splitting a code point.
/// Returns whether the complete input was accepted.
pub fn append_limited(target: &mut String, input: &str, max_bytes: usize) -> bool {
    let available = max_bytes.saturating_sub(target.len());
    if input.len() <= available {
        target.push_str(input);
        return true;
    }
    if available == 0 {
        return false;
    }
    let mut end = available.min(input.len());
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    target.push_str(&input[..end]);
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits() -> ResidencyLimits {
        ResidencyLimits {
            max_items: 3,
            max_bytes: 10,
            max_item_bytes: 6,
        }
    }

    #[test]
    fn history_evicts_oldest_items_under_count_and_byte_budgets() {
        let mut history = BoundedResidentHistory::new(limits());
        history.push("aa", 2);
        history.push("bbbb", 4);
        history.push("cccc", 4);
        assert_eq!(history.len(), 3);
        history.push("dd", 2);
        assert_eq!(
            history.iter().collect::<Vec<_>>(),
            vec![&"bbbb", &"cccc", &"dd"]
        );
        assert_eq!(history.evicted(), EvictionStats { items: 1, bytes: 2 });
        assert_eq!(history.resident_bytes(), 10);
    }

    #[test]
    fn limited_input_never_splits_utf8() {
        let mut draft = String::new();
        assert!(!append_limited(&mut draft, "aé", 2));
        assert_eq!(draft, "a");
        assert!(append_limited(&mut draft, "é", 3));
        assert_eq!(draft, "aé");
    }
}
