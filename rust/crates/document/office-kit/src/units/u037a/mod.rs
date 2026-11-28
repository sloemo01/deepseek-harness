//! Host LibreOffice Kit provider with reusable converters, shared admission,
//! and private disk input/output.
//!
//! Rust port of `packages/document/office-kit/src/{errors,identity,types,queue,
//! output,locate}.ts`. The converter engine process binding and remote
//! service wiring belong to the composition layer; this unit owns the
//! classified failure taxonomy, converter-owned identities, operation/output
//! types, and the content-addressed conversion queue core.
//!
//! NOTE on hashing: TS uses Node's SHA-256 for the content digest. The
//! workspace has no sha2 dependency, so this unit ships a self-contained
//! pure-Rust SHA-256 producing identical digests.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};

/// Classified conversion failure code; lowercase spellings are wire values
/// and client localization keys (`document-render/failed` reasons).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfficeKitErrorCode {
    InputTooLarge,
    OutputTooLarge,
    InvalidDocument,
    UnsupportedFormat,
    InvalidOutput,
    Timeout,
    Unavailable,
    Failed,
    Busy,
    SourceChanged,
    InvalidRequest,
}

impl OfficeKitErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InputTooLarge => "input-too-large",
            Self::OutputTooLarge => "output-too-large",
            Self::InvalidDocument => "invalid-document",
            Self::UnsupportedFormat => "unsupported-format",
            Self::InvalidOutput => "invalid-output",
            Self::Timeout => "timeout",
            Self::Unavailable => "unavailable",
            Self::Failed => "failed",
            Self::Busy => "busy",
            Self::SourceChanged => "source-changed",
            Self::InvalidRequest => "invalid-request",
        }
    }
}

/// Classified conversion failure; engine details stay in the cause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficeKitError {
    pub code: OfficeKitErrorCode,
    pub message: String,
}

impl OfficeKitError {
    pub fn new(code: OfficeKitErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for OfficeKitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for OfficeKitError {}

/// Self-contained SHA-256 (FIPS 180-4), matching Node's `createHash('sha256')`.
pub mod sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    /// Streaming SHA-256 over successive update chunks.
    #[derive(Clone)]
    pub struct Sha256 {
        state: [u32; 8],
        buffer: Vec<u8>,
        length: u64,
    }

    impl Default for Sha256 {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Sha256 {
        pub fn new() -> Self {
            Self {
                state: [
                    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c,
                    0x1f83d9ab, 0x5be0cd19,
                ],
                buffer: Vec::new(),
                length: 0,
            }
        }

        pub fn update(&mut self, mut data: &[u8]) -> &mut Self {
            self.length += data.len() as u64;
            if !self.buffer.is_empty() {
                let need = 64 - self.buffer.len();
                let take = need.min(data.len());
                self.buffer.extend_from_slice(&data[..take]);
                data = &data[take..];
                if self.buffer.len() == 64 {
                    let block = self.buffer.clone();
                    self.compress(&block);
                    self.buffer.clear();
                }
            }
            while data.len() >= 64 {
                self.compress(&data[..64]);
                data = &data[64..];
            }
            self.buffer.extend_from_slice(data);
            self
        }

        fn compress(&mut self, block: &[u8]) {
            let mut w = [0u32; 64];
            for index in 0..16 {
                w[index] = u32::from_be_bytes([
                    block[index * 4],
                    block[index * 4 + 1],
                    block[index * 4 + 2],
                    block[index * 4 + 3],
                ]);
            }
            for index in 16..64 {
                let s0 = w[index - 15].rotate_right(7)
                    ^ w[index - 15].rotate_right(18)
                    ^ (w[index - 15] >> 3);
                let s1 = w[index - 2].rotate_right(17)
                    ^ w[index - 2].rotate_right(19)
                    ^ (w[index - 2] >> 10);
                w[index] = w[index - 16]
                    .wrapping_add(s0)
                    .wrapping_add(w[index - 7])
                    .wrapping_add(s1);
            }
            let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
            for index in 0..64 {
                let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
                let ch = (e & f) ^ ((!e) & g);
                let temp1 = h
                    .wrapping_add(s1)
                    .wrapping_add(ch)
                    .wrapping_add(K[index])
                    .wrapping_add(w[index]);
                let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
                let maj = (a & b) ^ (a & c) ^ (b & c);
                let temp2 = s0.wrapping_add(maj);
                h = g;
                g = f;
                f = e;
                e = d.wrapping_add(temp1);
                d = c;
                c = b;
                b = a;
                a = temp1.wrapping_add(temp2);
            }
            self.state[0] = self.state[0].wrapping_add(a);
            self.state[1] = self.state[1].wrapping_add(b);
            self.state[2] = self.state[2].wrapping_add(c);
            self.state[3] = self.state[3].wrapping_add(d);
            self.state[4] = self.state[4].wrapping_add(e);
            self.state[5] = self.state[5].wrapping_add(f);
            self.state[6] = self.state[6].wrapping_add(g);
            self.state[7] = self.state[7].wrapping_add(h);
        }

        pub fn digest_hex(mut self) -> String {
            let bit_length = self.length * 8;
            self.update(&[0x80]);
            while self.buffer.len() % 64 != 56 {
                self.length -= 1; // length already counted; padding must not inflate the message length
                self.update(&[0]);
            }
            // Append bit length manually.
            let mut block = self.buffer.clone();
            block.extend_from_slice(&bit_length.to_be_bytes());
            while block.len() >= 64 {
                self.compress(&block[..64].to_vec());
                block = block[64..].to_vec();
            }
            self.buffer.clear();
            let mut out = String::new();
            for word in self.state {
                out.push_str(&format!("{word:08x}"));
            }
            out
        }
    }

    /// One-shot hex digest over concatenated parts.
    pub fn sha256_hex(parts: &[&[u8]]) -> String {
        let mut hash = Sha256::new();
        for part in parts {
            hash.update(part);
        }
        hash.digest_hex()
    }
}

/// Engine operation applied to one admitted source; its JSON form
/// distinguishes cached outputs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum OfficeOperation {
    Pdf,
    Images {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pages: Option<Vec<u64>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sheet: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        range: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dpi: Option<u64>,
        max_images: u64,
        max_pixels: u64,
        max_dimension: u64,
        max_bytes: u64,
    },
    Convert {
        format: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sheet: Option<String>,
    },
    Recalculate {
        format: String,
    },
}

/// One rendered page image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficeImage {
    pub page: u64,
    pub width: u64,
    pub height: u64,
    pub png: Vec<u8>,
}

/// Complete engine output for one operation kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OfficeOperationOutput {
    Pdf {
        pdf: Vec<u8>,
        missing_fonts: Vec<String>,
    },
    Images {
        images: Vec<OfficeImage>,
        page_count: u64,
        dpi: u64,
        missing_fonts: Vec<String>,
    },
    File {
        data: Vec<u8>,
        page_count: Option<u64>,
        missing_fonts: Vec<String>,
    },
}

/// Bytes a retained output occupies.
pub fn output_bytes(output: &OfficeOperationOutput) -> usize {
    match output {
        OfficeOperationOutput::Pdf { pdf, .. } => pdf.len(),
        OfficeOperationOutput::File { data, .. } => data.len(),
        OfficeOperationOutput::Images { images, .. } => {
            images.iter().map(|image| image.png.len()).sum()
        }
    }
}

/// Independent copy of every byte array and list in an output.
pub fn copy_output(output: &OfficeOperationOutput) -> OfficeOperationOutput {
    output.clone()
}

/// The converter-owned cache key: generation plus a content digest over
/// extension, operation JSON, and source bytes — exactly Node's
/// `sha256(extension \0 operationJson \0 bytes)` composition.
pub fn cache_key(generation: &str, extension: &str, operation_json: &str, bytes: &[u8]) -> String {
    let digest = sha256::sha256_hex(&[
        extension.as_bytes(),
        b"\0",
        operation_json.as_bytes(),
        b"\0",
        bytes,
    ]);
    format!("{generation}:{digest}")
}

/// Queue/service admission configuration.
#[derive(Debug, Clone)]
pub struct OfficeKitConfig {
    pub max_concurrent_conversions: u64,
    pub max_queued_jobs: u64,
    pub max_readers: u64,
    pub max_source_bytes: u64,
    pub max_background_jobs: u64,
    pub conversion_timeout_ms: u64,
    pub image_cache_max_bytes: u64,
}

impl Default for OfficeKitConfig {
    fn default() -> Self {
        Self {
            max_concurrent_conversions: 2,
            max_queued_jobs: 32,
            max_readers: 64,
            max_source_bytes: 128 * 1024 * 1024,
            max_background_jobs: 4,
            conversion_timeout_ms: 60_000,
            image_cache_max_bytes: 256 * 1024 * 1024,
        }
    }
}

impl OfficeKitConfig {
    pub fn validate(&self) -> Result<(), OfficeKitError> {
        for (field, value) in [
            ("maxConcurrentConversions", self.max_concurrent_conversions),
            ("maxQueuedJobs", self.max_queued_jobs),
            ("maxReaders", self.max_readers),
            ("maxSourceBytes", self.max_source_bytes),
        ] {
            if value < 1 {
                return Err(OfficeKitError::new(
                    OfficeKitErrorCode::InvalidRequest,
                    format!("office-kit: {field} must be a positive integer"),
                ));
            }
        }
        Ok(())
    }
}

/// Conversion priority; interactive work preempts speculative background.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum OfficeKitPriority {
    Background = 0,
    Interactive = 1,
}

/// Bounded LRU cache of finished outputs keyed by content cache key,
/// budgeted by byte occupation with whole-entry eviction.
pub struct OfficeOutputCache {
    entries: HashMap<String, OfficeOperationOutput>,
    order: VecDeque<String>,
    bytes: usize,
    max_bytes: usize,
}

impl OfficeOutputCache {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            bytes: 0,
            max_bytes,
        }
    }

    /// Insert one finished output, evicting least-recently-used entries
    /// until the budget fits. Oversized single entries are dropped, never
    /// stored — the cache is a shortcut, never an authority.
    pub fn insert(&mut self, key: &str, output: OfficeOperationOutput) {
        let size = output_bytes(&output);
        if size > self.max_bytes {
            return;
        }
        while self.bytes + size > self.max_bytes {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(evicted) = self.entries.remove(&oldest) {
                self.bytes -= output_bytes(&evicted);
            }
        }
        if let Some(previous) = self.entries.insert(key.to_string(), output) {
            self.bytes -= output_bytes(&previous);
            self.order.retain(|k| k != key);
        }
        self.bytes += size;
        self.order.push_back(key.to_string());
    }

    /// Read one entry, refreshing its recency.
    pub fn get(&mut self, key: &str) -> Option<OfficeOperationOutput> {
        let output = self.entries.get(key).cloned()?;
        self.order.retain(|k| k != key);
        self.order.push_back(key.to_string());
        Some(output)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Admission decision for one metadata-only job against the queue caps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    Admit,
    /// The queue is full of metadata-only jobs; the caller sees `busy`.
    RejectBusy,
    /// The source exceeds `maxSourceBytes`; the caller sees `input-too-large`.
    RejectInputTooLarge,
}

pub fn admit_job(queued: u64, source_size: u64, config: &OfficeKitConfig) -> Admission {
    if source_size > config.max_source_bytes {
        return Admission::RejectInputTooLarge;
    }
    if queued >= config.max_queued_jobs {
        return Admission::RejectBusy;
    }
    Admission::Admit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_known_vectors() {
        // SHA-256("") and SHA-256("abc") are standard test vectors.
        assert_eq!(
            sha256::sha256_hex(&[]),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256::sha256_hex(&[b"abc"]),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn cache_key_is_generation_scoped() {
        let key = cache_key("g1", "xlsx", "{\"kind\":\"pdf\"}", b"bytes");
        assert!(key.starts_with("g1:"));
        assert_eq!(key.len(), "g1:".len() + 64);
        // Distinct inputs produce distinct keys.
        assert_ne!(key, cache_key("g1", "xlsx", "{\"kind\":\"pdf\"}", b"other"));
    }

    #[test]
    fn cache_evicts_lru_within_budget() {
        let mut cache = OfficeOutputCache::new(10);
        let output = |byte: u8| OfficeOperationOutput::Pdf {
            pdf: vec![byte; 4],
            missing_fonts: vec![],
        };
        cache.insert("a", output(b'a'));
        cache.insert("b", output(b'b'));
        assert_eq!(cache.len(), 2);
        // Inserting a third entry evicts the least-recently-used.
        cache.insert("c", output(b'c'));
        assert_eq!(cache.len(), 2);
        assert!(cache.get("a").is_none());
        assert!(cache.get("b").is_some());
        // Oversized entries never store.
        cache.insert(
            "huge",
            OfficeOperationOutput::Pdf {
                pdf: vec![0; 100],
                missing_fonts: vec![],
            },
        );
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn admission_caps() {
        let config = OfficeKitConfig::default();
        assert_eq!(admit_job(0, 100, &config), Admission::Admit);
        assert_eq!(
            admit_job(0, config.max_source_bytes + 1, &config),
            Admission::RejectInputTooLarge
        );
        assert_eq!(
            admit_job(config.max_queued_jobs, 100, &config),
            Admission::RejectBusy
        );
    }
}
