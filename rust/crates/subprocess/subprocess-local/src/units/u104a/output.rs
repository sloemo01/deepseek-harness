//! Bounded output tails and private spill files shared by process providers.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;

/// Spill storage for one collected stream; `None` means tail-only collection.
pub struct SpillOptions {
    /// Whole-stream byte cap beyond which an incomplete spill is discarded.
    pub max_bytes: u64,
    /// Private directory receiving the spill file.
    pub dir: PathBuf,
    /// Owner-side report of a spill open or write failure, called at most once.
    pub on_failure: Box<dyn Fn(&io::Error, &str) + Send + Sync>,
}

/// Incremental read in whole-stream byte coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectorRead {
    pub bytes: Vec<u8>,
    pub next_offset: u64,
    pub lossy: bool,
    pub spill_path: Option<PathBuf>,
}

impl CollectorRead {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }
}

/// Final collected output: tail text bytes, truncation flag, and intact spill path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectedOutput {
    pub bytes: Vec<u8>,
    pub truncated: bool,
    pub spill_path: Option<PathBuf>,
}

impl CollectedOutput {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }
}

/// Collects one stream with a bounded in-memory tail and optional best-effort
/// complete-stream spill. Tail-keep is deliberate: errors and final results
/// cluster at the end, while the spill file covers the head.
pub struct OutputCollector {
    max_bytes: usize,
    label: String,
    chunks: Vec<Vec<u8>>,
    bytes: usize,
    dropped: bool,
    spill_file: Option<PathBuf>,
    spill_writer: Option<File>,
    spill_disabled: bool,
    total: u64,
}

impl OutputCollector {
    pub fn new(max_bytes: usize, label: impl Into<String>) -> Self {
        Self {
            max_bytes,
            label: label.into(),
            chunks: Vec::new(),
            bytes: 0,
            dropped: false,
            spill_file: None,
            spill_writer: None,
            spill_disabled: false,
            total: 0,
        }
    }

    /// Ingest one stream chunk. On first in-memory overflow, open the spill
    /// file and write all prior chunks before this one. Spill failures never
    /// interrupt in-memory collection because push runs on the stream hot path.
    pub fn push(&mut self, chunk: &[u8], spill: Option<&mut SpillOptions>) {
        self.total = self.total.saturating_add(chunk.len() as u64);
        let overflows = self.bytes + chunk.len() > self.max_bytes;
        if let Some(spill) = spill
            && !self.spill_disabled
            && (overflows || self.spill_writer.is_some())
        {
            self.spill_all(spill, chunk);
        }
        self.chunks.push(chunk.to_vec());
        self.bytes += chunk.len();
        while self.bytes > self.max_bytes {
            let excess = self.bytes - self.max_bytes;
            let head_len = self.chunks.first().map_or(0, Vec::len);
            if head_len <= excess {
                if let Some(head) = self.chunks.first() {
                    self.bytes -= head.len();
                }
                self.chunks.remove(0);
            } else {
                self.chunks[0].drain(..excess);
                self.bytes -= excess;
            }
            self.dropped = true;
        }
    }

    fn spill_all(&mut self, spill: &mut SpillOptions, chunk: &[u8]) {
        if self.total > spill.max_bytes {
            self.discard_spill();
            return;
        }
        let result = (|| -> io::Result<()> {
            if self.spill_writer.is_none() {
                let file = spill.dir.join(format!(
                    "dsh-subprocess-{}-{}-{}.log",
                    std::process::id(),
                    uuid::Uuid::new_v4().simple(),
                    self.label
                ));
                let mut options = OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode(0o600);
                }
                let mut writer = options.open(&file)?;
                for prior in &self.chunks {
                    writer.write_all(prior)?;
                }
                self.spill_file = Some(file);
                self.spill_writer = Some(writer);
            }
            self.spill_writer
                .as_mut()
                .expect("spill writer opened")
                .write_all(chunk)
        })();
        if let Err(error) = result {
            self.discard_spill();
            (spill.on_failure)(&error, &self.label);
        }
    }

    /// Stop spilling and remove the file once it can no longer hold the complete stream.
    fn discard_spill(&mut self) {
        self.spill_writer = None;
        if let Some(file) = self.spill_file.take() {
            let _ = fs::remove_file(file);
        }
        self.spill_disabled = true;
    }

    /// Incremental read in whole-stream byte coordinates. When `from_byte` has
    /// slid out of the tail window, the whole retained tail is returned with
    /// `lossy`; the gap is recoverable only from the spill file.
    pub fn read_from(&self, from_byte: u64) -> CollectorRead {
        let window_start = self.total.saturating_sub(self.bytes as u64);
        let lossy = from_byte < window_start;
        let tail = self.tail_bytes();
        let bytes = if lossy {
            tail
        } else {
            let skip = from_byte
                .saturating_sub(window_start)
                .min(self.bytes as u64) as usize;
            tail[skip..].to_vec()
        };
        CollectorRead {
            bytes,
            next_offset: self.total,
            lossy,
            spill_path: self.spill_file.clone(),
        }
    }

    /// Copy the retained raw tail with the complete observed stream length.
    pub fn snapshot(&self) -> (Vec<u8>, u64) {
        (self.tail_bytes(), self.total)
    }

    /// Seal the spill writer. Rust closes through drop; after settlement reads
    /// never point at a still-open file.
    pub fn seal(&mut self) {
        self.spill_writer = None;
    }

    /// Seal the spill file and return final tail output.
    pub fn finalize(mut self) -> CollectedOutput {
        self.seal();
        CollectedOutput {
            bytes: self.tail_bytes(),
            truncated: self.dropped,
            spill_path: self.spill_file.clone(),
        }
    }

    fn tail_bytes(&self) -> Vec<u8> {
        self.chunks.concat()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_plain(collector: &mut OutputCollector, chunk: &[u8]) {
        collector.push(chunk, None);
    }

    #[test]
    fn tail_is_byte_exact_across_chunk_boundaries() {
        let mut collector = OutputCollector::new(4, "stdout");
        push_plain(&mut collector, b"abc");
        push_plain(&mut collector, b"def");
        assert_eq!(collector.snapshot().0, b"cdef");
        let read = collector.read_from(2);
        assert_eq!(read.bytes, b"cdef");
        assert!(!read.lossy);
        assert_eq!(read.next_offset, 6);
    }

    #[test]
    fn spill_starts_on_first_overflow_and_contains_prior_chunks() {
        let directory =
            std::env::temp_dir().join(format!("dsh-spill-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let failures = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let failure_target = failures.clone();
        let mut spill = SpillOptions {
            max_bytes: 100,
            dir: directory.clone(),
            on_failure: Box::new(move |error, label| {
                failure_target
                    .lock()
                    .unwrap()
                    .push((error.to_string(), label.to_owned()));
            }),
        };
        let mut collector = OutputCollector::new(3, "stdout");
        collector.push(b"ab", Some(&mut spill));
        collector.push(b"cd", Some(&mut spill));
        let output = collector.finalize();
        assert_eq!(output.bytes, b"bcd");
        assert!(output.truncated);
        let spill_path = output.spill_path.unwrap();
        assert_eq!(fs::read(&spill_path).unwrap(), b"abcd");
        assert!(failures.lock().unwrap().is_empty());
        let _ = fs::remove_file(spill_path);
        let _ = fs::remove_dir(directory);
    }
}
