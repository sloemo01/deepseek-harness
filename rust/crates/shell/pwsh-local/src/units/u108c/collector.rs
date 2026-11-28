use dsh_subprocess_subprocess::OutputRead as TailRead;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

static SPILL_COUNTER: AtomicU64 = AtomicU64::new(0);
static DEFAULT_SPILL_DIR: OnceLock<PathBuf> = OnceLock::new();

fn private_spill_dir() -> io::Result<PathBuf> {
    if let Some(dir) = DEFAULT_SPILL_DIR.get() {
        return Ok(dir.clone());
    }
    for _ in 0..32 {
        let random = dsh_prelude::uuid::Uuid::new_v4().simple().to_string();
        let dir =
            std::env::temp_dir().join(format!("dsh-subprocess-{}-{random}", std::process::id()));
        match fs::create_dir(&dir) {
            Ok(()) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
                }
                return Ok(DEFAULT_SPILL_DIR.get_or_init(|| dir.clone()).clone());
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a private subprocess spill directory",
    ))
}

fn report_spill_failure(error: &io::Error, label: &str) {
    eprintln!(
        "dsh-subprocess-local: {label} spill failed; only the in-memory tail is retained: {error}"
    );
}

/// Byte-coordinate output read matching the subprocess collect reader shape.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollectedRead {
    pub text: String,
    pub next_offset: u64,
    pub lossy: bool,
    pub spill_path: Option<PathBuf>,
}

/// Final split output shape used by foreground results.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollectedOutput {
    pub text: String,
    pub truncated: bool,
    pub spill_path: Option<PathBuf>,
}

/// Bounded tail collector with the subprocess service's lazy full-stream spill
/// semantics. The collector is synchronous by design: output event ingestion
/// must not drop or reorder chunks while filesystem work is in progress.
pub struct OutputCollector {
    max_bytes: usize,
    label: &'static str,
    spill_max_bytes: u64,
    chunks: Vec<Vec<u8>>,
    bytes: usize,
    dropped: bool,
    spill_file: Option<File>,
    spill_path: Option<PathBuf>,
    spill_disabled: bool,
    total: u64,
}

impl OutputCollector {
    pub fn new(max_bytes: usize, label: &'static str, spill_max_bytes: u64) -> Self {
        Self {
            max_bytes,
            label,
            spill_max_bytes,
            chunks: Vec::new(),
            bytes: 0,
            dropped: false,
            spill_file: None,
            spill_path: None,
            spill_disabled: false,
            total: 0,
        }
    }

    pub fn total(&self) -> u64 {
        self.total
    }

    pub fn push(&mut self, chunk: &[u8]) {
        self.total = self.total.saturating_add(chunk.len() as u64);
        let overflows = self.bytes.saturating_add(chunk.len()) > self.max_bytes;
        if !self.spill_disabled && (overflows || self.spill_file.is_some()) {
            self.spill_all(chunk);
        }

        self.chunks.push(chunk.to_vec());
        self.bytes = self.bytes.saturating_add(chunk.len());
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

    /// Account for bytes an event stream reports but can no longer supply. A
    /// gap makes the whole-stream spill incomplete, so it is discarded while
    /// byte coordinates continue to reflect the real stream.
    pub fn note_gap(&mut self, bytes: u64) {
        if bytes == 0 {
            return;
        }
        self.total = self.total.saturating_add(bytes);
        self.dropped = true;
        self.discard_spill();
    }

    fn spill_all(&mut self, chunk: &[u8]) {
        if self.total > self.spill_max_bytes {
            self.discard_spill();
            return;
        }
        let result = (|| -> io::Result<()> {
            if self.spill_file.is_none() {
                let dir = private_spill_dir()?;
                let counter = SPILL_COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
                let random = dsh_prelude::uuid::Uuid::new_v4().simple().to_string();
                let path = dir.join(format!(
                    "dsh-subprocess-{}-{counter}-{}-{}.log",
                    std::process::id(),
                    &random[..12],
                    self.label
                ));
                let mut options = OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode(0o600);
                }
                let mut file = options.open(&path)?;
                for prior in &self.chunks {
                    file.write_all(prior)?;
                }
                self.spill_path = Some(path);
                self.spill_file = Some(file);
            }
            self.spill_file
                .as_mut()
                .expect("spill file opened above")
                .write_all(chunk)
        })();
        if let Err(error) = result {
            self.discard_spill();
            report_spill_failure(&error, self.label);
        }
    }

    fn discard_spill(&mut self) {
        self.spill_file = None;
        self.spill_disabled = true;
        if let Some(path) = self.spill_path.take() {
            let _ = fs::remove_file(path);
        }
    }

    fn retained(&self) -> Vec<u8> {
        self.chunks.concat()
    }

    pub fn read_from(&self, from_byte: u64) -> CollectedRead {
        let retained_len = self.bytes as u64;
        let window_start = self.total.saturating_sub(retained_len);
        let lossy = from_byte < window_start;
        let buffer = self.retained();
        let index = if lossy {
            0
        } else {
            from_byte
                .saturating_sub(window_start)
                .min(buffer.len() as u64) as usize
        };
        CollectedRead {
            text: String::from_utf8_lossy(&buffer[index..]).into_owned(),
            next_offset: self.total,
            lossy,
            spill_path: self.spill_path.clone(),
        }
    }

    /// Reconcile the event-fed collector with the provider's final bounded
    /// tail. When the two disagree, the event stream lost bytes: the final
    /// tail is still exact, but a spill assembled from events is not complete.
    pub fn reconcile_final_tail(&mut self, read: &TailRead) {
        let total = read.next_offset;
        let tail = read.bytes.clone();
        let exact = self.total == total && self.retained() == tail;
        if !exact {
            self.discard_spill();
            let tail_len = tail.len();
            self.bytes = tail_len;
            self.total = total;
            self.chunks = if tail.is_empty() {
                Vec::new()
            } else {
                vec![tail]
            };
            self.dropped = read.lossy || total > tail_len as u64;
        } else {
            self.dropped |= read.lossy;
        }
    }

    pub fn seal(&mut self) {
        self.spill_file = None;
    }

    pub fn finalize(&mut self) -> CollectedOutput {
        self.seal();
        CollectedOutput {
            text: String::from_utf8_lossy(&self.retained()).into_owned(),
            truncated: self.dropped,
            spill_path: self.spill_path.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collector_reads_byte_coordinates_and_flags_lossy_windows() {
        let mut collector = OutputCollector::new(4, "stdout", 1024);
        collector.push(b"abc");
        collector.push(b"de");
        let read = collector.read_from(0);
        assert_eq!(read.text, "bcde");
        assert_eq!(read.next_offset, 5);
        assert!(read.lossy);
        assert!(!collector.read_from(4).lossy);
        assert_eq!(collector.read_from(4).text, "e");
        assert_eq!(collector.read_from(99).text, "");
    }
}
