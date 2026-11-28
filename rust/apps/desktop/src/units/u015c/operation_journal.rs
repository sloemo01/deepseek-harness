//! Single-shell, bounded persistence for already-projected operation diagnostics.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use dsh_prelude::tokio::{
    self,
    io::{AsyncReadExt, AsyncWriteExt},
    sync::Notify,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OperationJournalLimits {
    pub segment_bytes: usize,
    pub record_bytes: usize,
    pub queued_bytes: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OperationJournalStatus {
    pub dropped: usize,
    pub failed: usize,
    pub queued_bytes: usize,
    pub disabled: bool,
    /// Damaged or oversized segments repaired; their lost record count is unknown.
    pub repaired_segments: usize,
}

#[derive(Debug)]
struct JournalState {
    queue: VecDeque<String>,
    queued_bytes: usize,
    dropped: usize,
    failed: usize,
    repaired_segments: usize,
    disabled: bool,
    closed: bool,
    writing: bool,
    initialized: bool,
}

/// Owns two known files and one serial writer; the owning shell must exclude other writers.
pub struct OperationJournal {
    directory: PathBuf,
    limits: OperationJournalLimits,
    state: Mutex<JournalState>,
    changed: Notify,
    abort: AtomicBool,
}

impl OperationJournal {
    pub fn new(
        directory: impl AsRef<Path>,
        limits: OperationJournalLimits,
    ) -> Result<Arc<Self>, String> {
        if limits.segment_bytes == 0
            || limits.record_bytes == 0
            || limits.queued_bytes == 0
            || limits.record_bytes > limits.segment_bytes
            || limits.record_bytes > limits.queued_bytes
        {
            return Err("Invalid operation journal budgets".to_string());
        }
        Ok(Arc::new(Self {
            directory: directory.as_ref().to_path_buf(),
            limits,
            state: Mutex::new(JournalState {
                queue: VecDeque::new(),
                queued_bytes: 0,
                dropped: 0,
                failed: 0,
                repaired_segments: 0,
                disabled: false,
                closed: false,
                writing: false,
                initialized: false,
            }),
            changed: Notify::new(),
            abort: AtomicBool::new(false),
        }))
    }

    /// Queue one prevalidated, whitelisted JSON record without awaiting disk I/O.
    pub fn enqueue(self: &Arc<Self>, record: &str) -> bool {
        let line = format!("{record}\n");
        let bytes = line.len();
        let mut state = self.state.lock().unwrap();
        if state.closed
            || state.disabled
            || bytes > self.limits.record_bytes
            || bytes + state.queued_bytes > self.limits.queued_bytes
            || record.contains(['\r', '\n'])
        {
            state.dropped += 1;
            return false;
        }
        state.queue.push_back(line);
        state.queued_bytes += bytes;
        if !state.writing {
            state.writing = true;
            let journal = Arc::clone(self);
            drop(state);
            tokio::spawn(async move { journal.write_queue().await });
        }
        true
    }

    pub fn status(&self) -> OperationJournalStatus {
        let state = self.state.lock().unwrap();
        OperationJournalStatus {
            dropped: state.dropped,
            failed: state.failed,
            queued_bytes: state.queued_bytes,
            disabled: state.disabled,
            repaired_segments: state.repaired_segments,
        }
    }

    fn aborted(&self) -> bool {
        self.abort.load(Ordering::SeqCst)
    }

    async fn wait_settled(&self) {
        loop {
            {
                let state = self.state.lock().unwrap();
                if !state.writing {
                    return;
                }
            }
            self.changed.notified().await;
        }
    }

    /// Stop accepting records and await completion of the owned writer.
    pub async fn close(&self) {
        self.state.lock().unwrap().closed = true;
        self.wait_settled().await;
    }

    /// Wait for queued records during shutdown without holding the application indefinitely.
    /// False means disabled, failure, or deadline; it does not confirm OS request settlement.
    pub async fn drain(&self, timeout_ms: u64) -> Result<bool, String> {
        if timeout_ms < 1 || timeout_ms > i32::MAX as u64 {
            return Err("Invalid journal drain deadline".to_string());
        }
        if self.status().disabled {
            return Ok(false);
        }
        let wait = async {
            loop {
                {
                    let state = self.state.lock().unwrap();
                    if state.disabled {
                        return false;
                    }
                    if !state.writing {
                        return true;
                    }
                }
                self.changed.notified().await;
            }
        };
        match tokio::time::timeout(Duration::from_millis(timeout_ms), wait).await {
            Ok(value) => Ok(value),
            Err(_) => {
                self.state.lock().unwrap().disabled = true;
                self.abort.store(true, Ordering::SeqCst);
                self.changed.notify_waiters();
                Ok(false)
            }
        }
    }

    fn fail_write(&self) {
        let mut state = self.state.lock().unwrap();
        state.disabled = true;
        state.failed += state.queue.len();
        state.queue.clear();
        state.queued_bytes = 0;
        state.writing = false;
        self.changed.notify_waiters();
    }

    async fn write_queue(self: Arc<Self>) {
        loop {
            let result = self.write_queue_inner().await;
            if result.is_err() {
                self.fail_write();
                return;
            }
            let done = {
                let mut state = self.state.lock().unwrap();
                if state.queue.is_empty() || state.disabled || self.aborted() {
                    state.writing = false;
                    true
                } else {
                    false
                }
            };
            self.changed.notify_waiters();
            if done {
                return;
            }
        }
    }

    async fn write_queue_inner(&self) -> std::io::Result<()> {
        create_private_dir(&self.directory).await?;
        if self.aborted() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "aborted",
            ));
        }
        let current = self.directory.join("operations.jsonl");
        let previous = self.directory.join("operations.previous.jsonl");
        {
            let initialized = self.state.lock().unwrap().initialized;
            if !initialized {
                self.prepare_segments(&current, &previous).await?;
                self.state.lock().unwrap().initialized = true;
            }
        }
        loop {
            let line = {
                let state = self.state.lock().unwrap();
                state.queue.front().cloned()
            };
            let Some(line) = line else { return Ok(()) };
            if self.aborted() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "aborted",
                ));
            }
            let bytes = line.len();
            let mut size = 0u64;
            match tokio::fs::metadata(&current).await {
                Ok(metadata) => size = metadata.len(),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            if self.aborted() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "aborted",
                ));
            }
            if size > self.limits.segment_bytes as u64 {
                write_private(&current, &[]).await?;
                self.state.lock().unwrap().repaired_segments += 1;
            } else if size + bytes as u64 > self.limits.segment_bytes as u64 {
                tokio::fs::rename(&current, &previous).await?;
            }
            if self.aborted() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "aborted",
                ));
            }
            append_private(&current, line.as_bytes()).await?;
            let mut state = self.state.lock().unwrap();
            if state.queue.front().is_some_and(|front| front == &line) {
                state.queue.pop_front();
                state.queued_bytes = state.queued_bytes.saturating_sub(bytes);
            }
        }
    }

    async fn prepare_segments(&self, current: &Path, previous: &Path) -> std::io::Result<()> {
        match tokio::fs::metadata(previous).await {
            Ok(metadata) => {
                if metadata.len() > self.limits.segment_bytes as u64 {
                    write_private(previous, &[]).await?;
                    self.state.lock().unwrap().repaired_segments += 1;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        if self.aborted() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "aborted",
            ));
        }
        let mut options = tokio::fs::OpenOptions::new();
        options.read(true).write(true).create(true);
        #[cfg(unix)]
        {
            options.mode(0o600);
        }
        let mut handle = options.open(current).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ =
                tokio::fs::set_permissions(current, std::fs::Permissions::from_mode(0o600)).await;
        }
        let size = handle.metadata().await?.len() as usize;
        if self.aborted() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "aborted",
            ));
        }
        if size > self.limits.segment_bytes {
            handle.set_len(0).await?;
            self.state.lock().unwrap().repaired_segments += 1;
        } else if size > 0 {
            use tokio::io::{AsyncSeekExt, SeekFrom};
            handle.seek(SeekFrom::Start(0)).await?;
            let mut body = vec![0u8; size];
            handle.read_exact(&mut body).await?;
            if body.last() != Some(&b'\n') {
                let keep = body
                    .iter()
                    .rposition(|byte| *byte == b'\n')
                    .map_or(0, |index| index + 1);
                handle.set_len(keep as u64).await?;
                self.state.lock().unwrap().repaired_segments += 1;
            }
        }
        if self.aborted() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "aborted",
            ));
        }
        Ok(())
    }
}

async fn create_private_dir(path: &Path) -> std::io::Result<()> {
    tokio::fs::create_dir_all(path).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).await?;
    }
    Ok(())
}

async fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        options.mode(0o600);
    }
    let mut file = options.open(path).await?;
    file.write_all(bytes).await
}

async fn append_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = tokio::fs::OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    {
        options.mode(0o600);
    }
    let mut file = options.open(path).await?;
    file.write_all(bytes).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits() -> OperationJournalLimits {
        OperationJournalLimits {
            segment_bytes: 40,
            record_bytes: 20,
            queued_bytes: 40,
        }
    }

    #[tokio::test]
    async fn writes_records_within_segment() {
        let root = std::env::temp_dir().join(format!("dsh-journal-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let journal = OperationJournal::new(&root, limits()).unwrap();
        assert!(journal.enqueue("{\"a\":1}"));
        assert!(journal.enqueue("{\"b\":2}"));
        assert!(journal.enqueue("{\"c\":3}"));
        journal.close().await;
        assert_eq!(journal.status().failed, 0);
        eprintln!(
            "root={} current={:?} previous={:?} status={:?}",
            root.display(),
            std::fs::read_to_string(root.join("operations.jsonl")),
            std::fs::read_to_string(root.join("operations.previous.jsonl")),
            journal.status()
        );
        assert_eq!(
            std::fs::read_to_string(root.join("operations.jsonl")).unwrap(),
            "{\"a\":1}\n{\"b\":2}\n{\"c\":3}\n"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn drops_newlines_and_budget_overflow() {
        let root = std::env::temp_dir().join(format!("dsh-journal-drop-{}", std::process::id()));
        let journal = OperationJournal::new(&root, limits()).unwrap();
        assert!(!journal.enqueue("x\ny"));
        assert_eq!(journal.status().dropped, 1);
        assert!(!journal.enqueue(&"x".repeat(30)));
        assert_eq!(journal.status().dropped, 2);
    }

    #[tokio::test]
    async fn repairs_unfinished_committed_tail() {
        let root = std::env::temp_dir().join(format!("dsh-journal-repair-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("operations.jsonl"), "{\"ok\":1}\n{\"partial").unwrap();
        let journal = OperationJournal::new(
            &root,
            OperationJournalLimits {
                segment_bytes: 200,
                record_bytes: 100,
                queued_bytes: 100,
            },
        )
        .unwrap();
        assert!(journal.enqueue("{\"new\":1}"));
        journal.close().await;
        assert_eq!(
            std::fs::read_to_string(root.join("operations.jsonl")).unwrap(),
            "{\"ok\":1}\n{\"new\":1}\n"
        );
        assert_eq!(journal.status().repaired_segments, 1);
        let _ = std::fs::remove_dir_all(&root);
    }
}
