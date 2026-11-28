//! Bounded per-job output ring with absolute UTF-8 byte offsets.

use std::collections::VecDeque;

use super::types::{JobAppendOptions, JobChannel, JobChunk, JobOutputRead};

/// One retained ring entry; `bytes` caches the chunk's UTF-8 length.
#[derive(Debug, Clone)]
struct RingChunk {
    at: u64,
    text: String,
    bytes: u64,
    channel: Option<JobChannel>,
    gap_before: bool,
}

/// The UTF-8-safe tail of `text` no longer than `max_bytes`.
///
/// The byte cut advances past UTF-8 continuation bytes so the surviving text
/// never starts inside a code point, matching `utf8Tail` in `ring.ts`.
fn utf8_tail(text: &str, max_bytes: u64) -> (String, u64) {
    let raw = text.as_bytes();
    let mut start = raw.len().saturating_sub(max_bytes as usize);
    while start < raw.len() && (raw[start] & 0xC0) == 0x80 {
        start += 1;
    }
    let tail = &raw[start..];
    // The continuation-byte scan guarantees a valid boundary. A cap-induced
    // empty tail is valid as well.
    let tail_text = std::str::from_utf8(tail).unwrap_or("").to_owned();
    let bytes = tail_text.len() as u64;
    (tail_text, bytes)
}

/// Bounded output ring. Offsets stay absolute across eviction: `earliest`
/// only ever advances.
#[derive(Debug, Default)]
pub struct OutputRing {
    chunks: VecDeque<RingChunk>,
    pub retained_bytes: u64,
    /// Total UTF-8 bytes ever appended — the offset the next chunk starts at.
    pub total: u64,
    /// Offset of the oldest retained byte (equal to `total` when empty).
    pub earliest: u64,
}

impl OutputRing {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append one chunk and trim the head to `cap`. Empty chunks change
    /// nothing and return `false`.
    pub fn append(&mut self, text: &str, options: Option<JobAppendOptions>, cap: u64) -> bool {
        if text.is_empty() {
            return false;
        }
        let bytes = text.len() as u64;
        self.chunks.push_back(RingChunk {
            at: self.total,
            text: text.to_owned(),
            bytes,
            channel: options.and_then(|options| options.channel),
            gap_before: options.is_some_and(|options| options.gap_before),
        });
        self.total += bytes;
        self.retained_bytes += bytes;
        self.trim(cap);
        true
    }

    /// Drop retained head chunks until the ring fits `cap`. A lone oversized
    /// chunk keeps only its UTF-8-safe tail and is marked `gapBefore`.
    pub fn trim(&mut self, cap: u64) {
        while self.retained_bytes > cap && self.chunks.len() > 1 {
            let Some(dropped) = self.chunks.pop_front() else {
                break;
            };
            self.retained_bytes -= dropped.bytes;
        }
        if self.chunks.len() == 1 {
            let single = self.chunks.front_mut().expect("length checked one chunk");
            if single.bytes > cap {
                let (tail_text, tail_bytes) = utf8_tail(&single.text, cap);
                single.at += single.bytes - tail_bytes;
                single.text = tail_text;
                single.bytes = tail_bytes;
                single.gap_before = true;
                self.retained_bytes = tail_bytes;
            }
        }
        self.earliest = self.chunks.front().map_or(self.total, |chunk| chunk.at);
    }

    /// Return fresh chunks overlapping `[from, total)` without consuming them.
    pub fn read_from(&self, from: u64) -> JobOutputRead {
        let chunks = self
            .chunks
            .iter()
            .filter(|chunk| chunk.at + chunk.bytes > from)
            .map(|chunk| JobChunk {
                at: chunk.at,
                text: chunk.text.clone(),
                channel: chunk.channel,
                gap_before: chunk.gap_before,
            })
            .collect();
        JobOutputRead {
            chunks,
            next: self.total,
            lossy: from < self.earliest,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assigns_utf8_absolute_offsets_and_drops_empty_chunks() {
        let mut ring = OutputRing::new();
        assert!(!ring.append("", None, 1024));
        assert!(ring.append(
            "héllo",
            Some(JobAppendOptions {
                channel: Some(JobChannel::Stdout),
                gap_before: false,
            }),
            1024
        ));
        assert!(ring.append(
            "wörld",
            Some(JobAppendOptions {
                channel: Some(JobChannel::Stderr),
                gap_before: true,
            }),
            1024
        ));
        assert_eq!(ring.total, 12);
        assert_eq!(ring.retained_bytes, 12);
        let read = ring.read_from(0);
        assert_eq!(read.chunks.len(), 2);
        assert_eq!(read.chunks[0].at, 0);
        assert_eq!(read.chunks[1].at, 6);
        assert!(!read.lossy);
    }

    #[test]
    fn oversized_single_chunk_keeps_utf8_safe_tail() {
        let mut ring = OutputRing::new();
        ring.append("ééé", None, 3);
        assert_eq!(ring.retained_bytes, 2);
        assert_eq!(ring.earliest, 4);
        let read = ring.read_from(0);
        assert_eq!(read.chunks.len(), 1);
        assert_eq!(read.chunks[0].text, "é");
        assert!(read.chunks[0].gap_before);
        assert!(read.lossy);
    }

    #[test]
    fn trims_whole_head_chunks() {
        let mut ring = OutputRing::new();
        ring.append("aaaa", None, 8);
        ring.append("bbbb", None, 8);
        ring.append("cc", None, 8);
        assert_eq!(ring.earliest, 4);
        assert_eq!(ring.retained_bytes, 6);
        assert!(ring.read_from(0).lossy);
        assert!(!ring.read_from(4).lossy);
    }
}
