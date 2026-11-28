//! Bounded model-facing output retention.
//!
//! The retainers own only the mechanical question "what did we keep, what did
//! we omit?". Tool packages retain ownership of grouping, line numbering,
//! provider state, spill files, and recovery prose.

use serde::{Deserialize, Serialize};

/// How much content the retainer omitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Omitted {
    /// Nothing was omitted.
    None,
    /// Every unit/byte was observed, so the omitted count is precise.
    Exact { count: usize },
    /// Content was omitted without a count supplied by the caller.
    Unknown,
}

/// The caller receives this after each `push()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PushDecision {
    /// Was this whole unit / all of this chunk's bytes retained?
    pub kept: bool,
    /// Cumulative: has the retainer omitted anything due to the budget yet?
    pub truncated: bool,
}

/// Final result for ordered logical units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainedItems<T> {
    pub items: Vec<T>,
    pub truncated: bool,
    pub seen: usize,
    pub kept: usize,
    pub omitted: Omitted,
}

/// Final result for byte-oriented text streams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainedText {
    pub text: String,
    pub truncated: bool,
    pub omitted_bytes: Omitted,
}

/// Item retention strategy. Only head retention exists in v1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemRetentionStrategy {
    /// Keep the first `max_items` units.
    pub max_items: usize,
}

/// Text retention strategy: keep a prefix, a suffix, or both, counted in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextRetentionStrategy {
    /// Keep the first `max_bytes` bytes.
    Head { max_bytes: usize },
    /// Keep the final `max_bytes` bytes. Requires reading to the end.
    Tail { max_bytes: usize },
    /// Keep a stable prefix and suffix, omitting the middle.
    HeadTail {
        head_bytes: usize,
        tail_bytes: usize,
    },
}

/// Unit noun used in standardized retention notices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RetentionUnit {
    Items,
    Bytes,
    Chars,
    Lines,
}

impl RetentionUnit {
    fn as_str(self) -> &'static str {
        match self {
            Self::Items => "items",
            Self::Bytes => "bytes",
            Self::Chars => "chars",
            Self::Lines => "lines",
        }
    }
}

/// Limit shape carried by a neutral retention notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetentionLimit {
    Single(usize),
    HeadTail { head: usize, tail: usize },
}

/// A neutral, tool-agnostic description of one retention outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetentionNotice {
    /// Tool/scope label, e.g. `grep`, `web_fetch`, `bash stdout`.
    pub scope: String,
    pub strategy: &'static str,
    pub unit: RetentionUnit,
    pub limit: RetentionLimit,
    pub kept: usize,
    pub omitted: Omitted,
}

/// Bounds an ordered stream of logical units, keeping the first `max_items`.
#[derive(Debug, Clone)]
pub struct ItemRetainer<T> {
    max_items: usize,
    items: Vec<T>,
    seen: usize,
    omitted_count: usize,
}

impl<T> ItemRetainer<T> {
    /// Create a head retainer.
    pub fn new(strategy: ItemRetentionStrategy) -> Self {
        Self {
            max_items: strategy.max_items,
            items: Vec::new(),
            seen: 0,
            omitted_count: 0,
        }
    }

    /// Offer one logical unit. Callers keep pushing all observed units so the
    /// final omitted count is exact.
    pub fn push(&mut self, item: T) -> PushDecision {
        self.seen += 1;
        if self.items.len() < self.max_items {
            self.items.push(item);
            PushDecision {
                kept: true,
                truncated: false,
            }
        } else {
            self.omitted_count += 1;
            PushDecision {
                kept: false,
                truncated: true,
            }
        }
    }

    /// Finalize and report what was kept and omitted.
    pub fn finish(self) -> RetainedItems<T> {
        let truncated = self.omitted_count > 0;
        RetainedItems {
            kept: self.items.len(),
            items: self.items,
            truncated,
            seen: self.seen,
            omitted: if truncated {
                Omitted::Exact {
                    count: self.omitted_count,
                }
            } else {
                Omitted::None
            },
        }
    }
}

fn trim_trailing_partial_utf8(bytes: &[u8]) -> &[u8] {
    if bytes.is_empty() {
        return bytes;
    }
    let mut index = bytes.len() - 1;
    while (bytes[index] & 0xc0) == 0x80 && bytes.len() - index <= 3 {
        if index == 0 {
            return bytes;
        }
        index -= 1;
    }
    let lead = bytes[index];
    let expected = if lead < 0x80 {
        1
    } else if lead < 0xe0 {
        2
    } else if lead < 0xf0 {
        3
    } else if lead < 0xf8 {
        4
    } else {
        0
    };
    if expected == 0 {
        return bytes;
    }
    if bytes.len() - index < expected {
        &bytes[..index]
    } else {
        bytes
    }
}

fn trim_leading_continuation_utf8(bytes: &[u8]) -> &[u8] {
    let mut index = 0;
    while index < bytes.len() && (bytes[index] & 0xc0) == 0x80 {
        index += 1;
    }
    &bytes[index..]
}

fn concat(chunks: &[Vec<u8>]) -> Vec<u8> {
    let length = chunks.iter().map(Vec::len).sum();
    let mut output = Vec::with_capacity(length);
    for chunk in chunks {
        output.extend_from_slice(chunk);
    }
    output
}

/// Bounds a byte-oriented text stream, keeping a prefix, a suffix, or both.
///
/// Memory stays bounded by the two caps plus one offered chunk. Finishing trims
/// partial UTF-8 sequences at true omission cuts, so the retainer itself never
/// introduces a replacement character at a boundary.
#[derive(Debug, Clone)]
pub struct TextRetainer {
    prefix_cap: usize,
    suffix_cap: usize,
    prefix_chunks: Vec<Vec<u8>>,
    prefix_held: usize,
    suffix_chunks: Vec<Vec<u8>>,
    suffix_held: usize,
    total: usize,
}

impl TextRetainer {
    /// Create a retainer for one strategy.
    pub fn new(strategy: TextRetentionStrategy) -> Self {
        let (prefix_cap, suffix_cap) = match strategy {
            TextRetentionStrategy::Head { max_bytes } => (max_bytes, 0),
            TextRetentionStrategy::Tail { max_bytes } => (0, max_bytes),
            TextRetentionStrategy::HeadTail {
                head_bytes,
                tail_bytes,
            } => (head_bytes, tail_bytes),
        };
        Self {
            prefix_cap,
            suffix_cap,
            prefix_chunks: Vec::new(),
            prefix_held: 0,
            suffix_chunks: Vec::new(),
            suffix_held: 0,
            total: 0,
        }
    }

    /// Offer the next bytes of the stream.
    pub fn push(&mut self, chunk: impl AsRef<[u8]>) -> PushDecision {
        let bytes = chunk.as_ref();
        let before = self.total;
        self.total += bytes.len();

        let room = self.prefix_cap.saturating_sub(self.prefix_held);
        let take = room.min(bytes.len());
        if take > 0 {
            self.prefix_chunks.push(bytes[..take].to_vec());
            self.prefix_held += take;
        }

        if self.suffix_cap > 0 {
            self.suffix_chunks.push(bytes.to_vec());
            self.suffix_held += bytes.len();
            while self
                .suffix_chunks
                .first()
                .is_some_and(|head| self.suffix_held - head.len() >= self.suffix_cap)
            {
                let head = self.suffix_chunks.remove(0);
                self.suffix_held -= head.len();
            }
            if self.suffix_held > self.suffix_cap {
                let excess = self.suffix_held - self.suffix_cap;
                if let Some(head) = self.suffix_chunks.first_mut() {
                    head.drain(..excess.min(head.len()));
                    self.suffix_held -= excess;
                }
            }
        }

        let dropped_this_chunk = self.omitted_at(self.total) > self.omitted_at(before);
        PushDecision {
            kept: !dropped_this_chunk,
            truncated: self.omitted_at(self.total) > 0,
        }
    }

    /// Bytes omitted once `total` bytes have been seen.
    fn omitted_at(&self, total: usize) -> usize {
        let prefix_len = total.min(self.prefix_cap);
        let suffix_len = (total - prefix_len).min(self.suffix_cap);
        total - prefix_len - suffix_len
    }

    /// Finalize: decode the retained prefix and suffix and report exact omitted
    /// bytes, including bytes dropped only to preserve UTF-8 boundaries.
    pub fn finish(self) -> RetainedText {
        let prefix_len = self.total.min(self.prefix_cap);
        let suffix_len = (self.total - prefix_len).min(self.suffix_cap);
        let prefix = concat(&self.prefix_chunks);
        let suffix_all = concat(&self.suffix_chunks);
        let suffix_start = self.suffix_held.saturating_sub(suffix_len);
        let suffix = &suffix_all[suffix_start.min(suffix_all.len())..];

        let budget_omitted = self.omitted_at(self.total);
        let (kept_prefix, kept_suffix, text) = if budget_omitted > 0 {
            let kept_prefix = trim_trailing_partial_utf8(&prefix);
            let kept_suffix = trim_leading_continuation_utf8(suffix);
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(kept_prefix),
                String::from_utf8_lossy(kept_suffix)
            );
            (kept_prefix, kept_suffix, text)
        } else {
            let mut whole = prefix.clone();
            whole.extend_from_slice(suffix);
            (
                prefix.as_slice(),
                suffix,
                String::from_utf8_lossy(&whole).into_owned(),
            )
        };

        let omitted = self.total - kept_prefix.len() - kept_suffix.len();
        let truncated = omitted > 0;
        RetainedText {
            text,
            truncated,
            omitted_bytes: if truncated {
                Omitted::Exact { count: omitted }
            } else {
                Omitted::None
            },
        }
    }
}

/// Standardized, false-precision-safe wording for one omission value.
pub fn describe_omitted(omitted: Omitted, unit: RetentionUnit) -> String {
    match omitted {
        Omitted::None => String::new(),
        Omitted::Exact { count } => format!("Omitted {count} {}.", unit.as_str()),
        Omitted::Unknown => format!("More {} were omitted.", unit.as_str()),
    }
}

/// Turn a retention outcome into a one-line footer. Recovery wording remains
/// tool-owned; the two non-empty halves are joined with one space.
pub fn format_retention_notice(
    notice: &RetentionNotice,
    recovery: impl FnOnce(&RetentionNotice) -> String,
) -> String {
    [
        describe_omitted(notice.omitted, notice.unit),
        recovery(notice),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" ")
}

/// Cap `text` at `max_chars` UTF-16 code units without introducing a lone high
/// surrogate. Rust strings are already well-formed UTF-8, so this matters when
/// a limit falls between the two halves of an astral codepoint.
pub fn truncate_without_splitting_surrogate_pair(text: &str, max_chars: usize) -> String {
    let units = text.encode_utf16().collect::<Vec<_>>();
    if units.len() <= max_chars {
        return text.to_owned();
    }
    let mut end = max_chars;
    if end > 0
        && end < units.len()
        && (0xd800..0xdc00).contains(&units[end - 1])
        && (0xdc00..0xe000).contains(&units[end])
    {
        end -= 1;
    }
    String::from_utf16(&units[..end]).unwrap_or_else(|_| text.chars().take(max_chars).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_retainer_counts_exact_omissions() {
        let mut retainer = ItemRetainer::new(ItemRetentionStrategy { max_items: 2 });
        assert_eq!(
            retainer.push("a"),
            PushDecision {
                kept: true,
                truncated: false
            }
        );
        assert_eq!(
            retainer.push("b"),
            PushDecision {
                kept: true,
                truncated: false
            }
        );
        assert_eq!(
            retainer.push("c"),
            PushDecision {
                kept: false,
                truncated: true
            }
        );
        let result = retainer.finish();
        assert_eq!(result.items, vec!["a", "b"]);
        assert_eq!(result.seen, 3);
        assert_eq!(result.kept, 2);
        assert_eq!(result.omitted, Omitted::Exact { count: 1 });
    }

    #[test]
    fn head_text_retainer_preserves_utf8_boundaries() {
        let mut retainer = TextRetainer::new(TextRetentionStrategy::Head { max_bytes: 3 });
        retainer.push("abé".as_bytes());
        let result = retainer.finish();
        assert_eq!(result.text, "ab");
        assert_eq!(result.omitted_bytes, Omitted::Exact { count: 2 });
    }

    #[test]
    fn tail_text_retainer_keeps_suffix() {
        let mut retainer = TextRetainer::new(TextRetentionStrategy::Tail { max_bytes: 4 });
        retainer.push("abcdef".as_bytes());
        let result = retainer.finish();
        assert_eq!(result.text, "cdef");
        assert_eq!(result.omitted_bytes, Omitted::Exact { count: 2 });
    }

    #[test]
    fn head_tail_omits_middle() {
        let mut retainer = TextRetainer::new(TextRetentionStrategy::HeadTail {
            head_bytes: 2,
            tail_bytes: 2,
        });
        assert!(retainer.push("abcdef".as_bytes()).truncated);
        let result = retainer.finish();
        assert_eq!(result.text, "abef");
        assert_eq!(result.omitted_bytes, Omitted::Exact { count: 2 });
    }

    #[test]
    fn surrogate_cap_drops_unpaired_high_half() {
        assert_eq!(truncate_without_splitting_surrogate_pair("a😀b", 2), "a");
        assert_eq!(truncate_without_splitting_surrogate_pair("a😀b", 3), "a😀");
    }
}
