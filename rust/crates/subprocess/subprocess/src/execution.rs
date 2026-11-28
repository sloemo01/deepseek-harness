use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsString;
use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::pin::Pin;
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, watch};

#[derive(Debug, Clone)]
pub struct CancellationToken(watch::Sender<Option<Instant>>);

impl Default for CancellationToken {
    fn default() -> Self {
        Self(watch::Sender::new(None))
    }
}

impl CancellationToken {
    pub fn cancel(&self) {
        self.0.send_if_modified(|time| {
            if time.is_some() {
                return false;
            }
            *time = Some(Instant::now());
            true
        });
    }

    pub fn cancelled_at(&self) -> Option<Instant> {
        *self.0.borrow()
    }

    pub async fn cancelled(&self) {
        let mut changes = self.0.subscribe();
        let _ = changes.wait_for(Option::is_some).await;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    Cancelled,
    TimedOut,
    Killed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputStream {
    Stdout,
    Stderr,
}

#[derive(Debug, Clone)]
pub struct OutputChunk {
    pub stream: OutputStream,
    pub offset: u64,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct OutputRead {
    pub bytes: Vec<u8>,
    pub next_offset: u64,
    pub lossy: bool,
}

impl OutputRead {
    pub fn text(&self) -> std::borrow::Cow<'_, str> {
        String::from_utf8_lossy(&self.bytes)
    }
}

pub struct OutputTail {
    bytes: VecDeque<u8>,
    limit: usize,
    total: u64,
}

impl OutputTail {
    pub fn new(limit: usize) -> Self {
        Self {
            bytes: VecDeque::new(),
            limit,
            total: 0,
        }
    }

    pub fn push(&mut self, chunk: &[u8]) -> u64 {
        let offset = self.total;
        self.total += chunk.len() as u64;
        let keep = chunk.len().min(self.limit);
        let drop = self.bytes.len().saturating_sub(self.limit - keep);
        self.bytes.drain(..drop);
        self.bytes.extend(&chunk[chunk.len() - keep..]);
        offset
    }

    pub fn read_from(&self, offset: u64) -> OutputRead {
        let start = self.total - self.bytes.len() as u64;
        let index = offset.clamp(start, self.total) - start;
        OutputRead {
            bytes: self.bytes.iter().skip(index as usize).copied().collect(),
            next_offset: self.total,
            lossy: offset < start,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SpawnSpec {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    /// Explicit environment only. Include a PATH when launching via PATH lookup.
    pub env: BTreeMap<OsString, OsString>,
    pub stdin: Option<Vec<u8>>,
    pub stdout_limit: usize,
    pub stderr_limit: usize,
    pub drain_grace: Duration,
    pub cancellation: CancellationToken,
    pub deadline: Option<Instant>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ProcessOutcome {
    pub exit_code: Option<i32>,
    /// Native signal number on Unix.
    pub signal: Option<i32>,
    pub stopped: Option<StopReason>,
    /// A pipe was still open at the post-exit drain deadline.
    pub drain_expired: bool,
    pub stdout: OutputRead,
    pub stderr: OutputRead,
}

pub type ProcessWait = Pin<Box<dyn Future<Output = io::Result<ProcessOutcome>> + Send>>;

pub trait RunningProcess: Send {
    fn id(&self) -> Option<u32>;
    fn kill(&self);
    fn read_output(&self, stream: OutputStream, offset: u64) -> OutputRead;
    /// One bounded live listener. On lag, resync using the streams' byte offsets.
    fn take_events(&mut self) -> Option<broadcast::Receiver<OutputChunk>>;
    fn wait(self: Box<Self>) -> ProcessWait;
}

pub trait ExecutionProvider: Send + Sync {
    fn spawn(&self, spec: SpawnSpec) -> io::Result<Box<dyn RunningProcess>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_retains_exact_bytes_across_chunks_and_reports_independent_offsets() {
        let mut tail = OutputTail::new(4);
        assert_eq!(tail.push(b"abc"), 0);
        assert_eq!(tail.push(b"de"), 3);
        assert_eq!(
            tail.read_from(0),
            OutputRead {
                bytes: b"bcde".to_vec(),
                next_offset: 5,
                lossy: true
            }
        );
        assert_eq!(tail.read_from(4).bytes, b"e");
        assert!(!tail.read_from(4).lossy);
        assert!(tail.read_from(99).bytes.is_empty());
        tail.push(b"012345");
        assert_eq!(tail.read_from(5).bytes, b"2345");
        let mut disabled = OutputTail::new(0);
        disabled.push(b"x");
        assert_eq!(
            disabled.read_from(0),
            OutputRead {
                bytes: vec![],
                next_offset: 1,
                lossy: true
            }
        );
    }
}
