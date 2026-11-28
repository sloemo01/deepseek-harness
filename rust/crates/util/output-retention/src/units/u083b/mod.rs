//! Dependency-light retention library: bounded model-facing output plus exact
//! omission metadata. Tool-specific grouping, recovery prose, exit states, and
//! upstream incompleteness remain outside this package.

/// How much content the retainer omitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Omitted {
    None,
    Exact { count: usize },
    Unknown,
}

/// The caller receives this after each push.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PushDecision {
    /// Was this whole unit / all of this chunk's bytes retained?
    pub kept: bool,
    /// Cumulative: has the retainer omitted anything due to the budget yet?
    pub truncated: bool,
}

/// Final result for ordered logical units.
#[derive(Debug, Clone, PartialEq)]
pub struct RetainedItems<T> {
    pub items: Vec<T>,
    pub truncated: bool,
    /// Units observed by the retainer, not necessarily the upstream total.
    pub seen: usize,
    pub kept: usize,
    pub omitted: Omitted,
}

/// Final result for text streams. `omitted_bytes` counts bytes, never chars or lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainedText {
    pub text: String,
    pub truncated: bool,
    pub omitted_bytes: Omitted,
}

/// Item retention strategy. Only head retention exists in the oracle v1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemRetentionStrategy {
    /// Keep the first `max_items` units.
    Head { max_items: usize },
}

/// Text retention strategy, counted in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextRetentionStrategy {
    /// Keep the first `max_bytes` bytes.
    Head { max_bytes: usize },
    /// Keep the final `max_bytes` bytes.
    Tail { max_bytes: usize },
    /// Keep a stable prefix and suffix, omitting the middle.
    HeadTail {
        head_bytes: usize,
        tail_bytes: usize,
    },
}

/// A neutral, tool-agnostic description of one retention outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetentionNotice {
    /// Tool/scope label, for example `grep` or `bash stdout`.
    pub scope: String,
    pub strategy: RetentionNoticeStrategy,
    pub unit: RetentionUnit,
    pub limit: RetentionLimit,
    pub kept: usize,
    pub omitted: Omitted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetentionNoticeStrategy {
    Head,
    Tail,
    HeadTail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetentionUnit {
    Items,
    Bytes,
    Chars,
    Lines,
}

impl RetentionUnit {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Items => "items",
            Self::Bytes => "bytes",
            Self::Chars => "chars",
            Self::Lines => "lines",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetentionLimit {
    Single(usize),
    HeadTail { head: usize, tail: usize },
}

/// Bounds an ordered stream of logical units, keeping the first `max_items`.
pub struct ItemRetainer<T> {
    max_items: usize,
    items: Vec<T>,
    seen: usize,
    omitted_count: usize,
}

impl<T> ItemRetainer<T> {
    pub fn new(strategy: ItemRetentionStrategy) -> Self {
        let ItemRetentionStrategy::Head { max_items } = strategy;
        Self {
            max_items,
            items: Vec::new(),
            seen: 0,
            omitted_count: 0,
        }
    }

    /// Offer one unit. Callers keep pushing all observed units so the final
    /// omission count is exact.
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

/// Drop a trailing incomplete UTF-8 sequence so a prefix cut never emits a
/// replacement char at the boundary.
fn trim_trailing_partial_utf8(bytes: &[u8]) -> &[u8] {
    if bytes.is_empty() {
        return bytes;
    }
    let mut i = bytes.len() - 1;
    while (bytes[i] & 0xc0) == 0x80 && bytes.len() - i <= 3 {
        if i == 0 {
            return bytes;
        }
        i -= 1;
    }
    let lead = bytes[i];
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
    if bytes.len() - i < expected {
        &bytes[..i]
    } else {
        bytes
    }
}

/// Drop leading continuation bytes so a suffix cut starts on a lead/ASCII byte.
fn trim_leading_continuation_utf8(bytes: &[u8]) -> &[u8] {
    let mut i = 0;
    while i < bytes.len() && (bytes[i] & 0xc0) == 0x80 {
        i += 1;
    }
    &bytes[i..]
}

fn concat(chunks: &[Vec<u8>]) -> Vec<u8> {
    let len = chunks.iter().map(Vec::len).sum();
    let mut out = Vec::with_capacity(len);
    for chunk in chunks {
        out.extend_from_slice(chunk);
    }
    out
}

/// Bounds a byte-oriented text stream, keeping a prefix, suffix, or both. The
/// accumulator stays bounded by the two caps plus at most one incoming chunk.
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

    /// Offer one byte chunk. `kept` is true only when no byte of this chunk was dropped.
    pub fn push_bytes(&mut self, bytes: &[u8]) -> PushDecision {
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
                .is_some_and(|head| self.suffix_held.saturating_sub(head.len()) >= self.suffix_cap)
            {
                let head = self.suffix_chunks.remove(0);
                self.suffix_held -= head.len();
            }
            if self.suffix_held > self.suffix_cap && !self.suffix_chunks.is_empty() {
                let excess = self.suffix_held - self.suffix_cap;
                let head_len = self.suffix_chunks[0].len();
                let cut = excess.min(head_len);
                self.suffix_chunks[0].drain(..cut);
                self.suffix_held -= cut;
            }
        }

        let dropped_this_chunk = self.omitted_at(self.total) > self.omitted_at(before);
        PushDecision {
            kept: !dropped_this_chunk,
            truncated: self.omitted_at(self.total) > 0,
        }
    }

    /// Offer one UTF-8 string chunk.
    pub fn push_str(&mut self, chunk: &str) -> PushDecision {
        self.push_bytes(chunk.as_bytes())
    }

    /// Bytes omitted once `total` bytes have been seen.
    fn omitted_at(&self, total: usize) -> usize {
        let prefix_len = total.min(self.prefix_cap);
        let suffix_len = (total - prefix_len).min(self.suffix_cap);
        total - prefix_len - suffix_len
    }

    /// Finalize: decode retained prefix/suffix at UTF-8 boundaries and report
    /// the exact omitted byte count.
    pub fn finish(self) -> RetainedText {
        let prefix_len = self.total.min(self.prefix_cap);
        let suffix_len = (self.total - prefix_len).min(self.suffix_cap);
        let prefix = concat(&self.prefix_chunks);
        let suffix_all = concat(&self.suffix_chunks);
        let suffix_start = self.suffix_held.saturating_sub(suffix_len);
        let suffix = &suffix_all[suffix_start.min(suffix_all.len())..];

        let budget_omitted = self.omitted_at(self.total);
        let (kept_prefix, kept_suffix): (&[u8], &[u8]) = if budget_omitted > 0 {
            (
                trim_trailing_partial_utf8(&prefix),
                trim_leading_continuation_utf8(suffix),
            )
        } else {
            (&prefix, suffix)
        };
        let text = if budget_omitted > 0 {
            let mut text = String::from_utf8_lossy(kept_prefix).into_owned();
            text.push_str(&String::from_utf8_lossy(kept_suffix));
            text
        } else {
            let mut contiguous = Vec::with_capacity(prefix.len() + suffix.len());
            contiguous.extend_from_slice(&prefix);
            contiguous.extend_from_slice(suffix);
            String::from_utf8_lossy(&contiguous).into_owned()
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
        Omitted::Exact { count } => format!("Omitted {} {}.", count, unit.as_str()),
        Omitted::Unknown => format!("More {} were omitted.", unit.as_str()),
    }
}

/// Turn a retention outcome into a one-line footer: standardized omission
/// wording followed by tool-owned recovery guidance.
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

/// Cap text at `max_chars` UTF-16 code units without splitting a surrogate pair.
/// Rust strings are already well-formed, so the pair boundary rule simply keeps
/// the complete scalar value.
pub fn truncate_without_splitting_surrogate_pair(text: &str, max_chars: usize) -> String {
    if text.encode_utf16().count() <= max_chars {
        return text.to_string();
    }
    let mut units = 0;
    let mut out = String::new();
    for c in text.chars() {
        let width = c.len_utf16();
        if units + width > max_chars {
            break;
        }
        units += width;
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_retainer_counts_exact_omission() {
        let mut retainer = ItemRetainer::new(ItemRetentionStrategy::Head { max_items: 2 });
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
    fn text_head_tail_preserves_utf8_boundaries() {
        let mut retainer = TextRetainer::new(TextRetentionStrategy::HeadTail {
            head_bytes: 3,
            tail_bytes: 3,
        });
        retainer.push_str("ab😀cdef");
        let result = retainer.finish();
        assert!(result.truncated);
        assert!(!result.text.contains('\u{fffd}'));
        assert_eq!(result.text, "abdef");
        assert_eq!(result.omitted_bytes, Omitted::Exact { count: 5 });
    }

    #[test]
    fn adjacent_head_tail_decodes_as_contiguous_stream() {
        let mut retainer = TextRetainer::new(TextRetentionStrategy::HeadTail {
            head_bytes: 2,
            tail_bytes: 5,
        });
        retainer.push_str("ab😀");
        let result = retainer.finish();
        assert_eq!(result.text, "ab😀");
        assert_eq!(result.omitted_bytes, Omitted::None);
    }

    #[test]
    fn notice_wording_is_false_precision_safe() {
        assert_eq!(
            describe_omitted(Omitted::Exact { count: 3 }, RetentionUnit::Items),
            "Omitted 3 items."
        );
        assert_eq!(
            describe_omitted(Omitted::Unknown, RetentionUnit::Bytes),
            "More bytes were omitted."
        );
        assert_eq!(describe_omitted(Omitted::None, RetentionUnit::Bytes), "");
    }

    #[test]
    fn surrogate_cap_never_splits_pairs() {
        assert_eq!(truncate_without_splitting_surrogate_pair("a😀b", 2), "a");
        assert_eq!(truncate_without_splitting_surrogate_pair("a😀b", 3), "a😀");
    }
}
