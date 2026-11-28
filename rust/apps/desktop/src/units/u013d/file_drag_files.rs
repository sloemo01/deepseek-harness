//! Application-owned temporary exports and authorized borrowed files for native dragging.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use dsh_prelude::{
    anyhow::{Result, anyhow, bail},
    tokio::{fs, task::JoinHandle},
};
use dsh_util_file_drag::units::u067c::{DragFileName, FileDragHandle, resolve_drag_file_name};

const MAX_TOTAL_DRAG_FILE_BYTES: usize = 64 * 1024 * 1024;
const DELIVERED_FILE_RETENTION_MS: u64 = 60_000;
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug)]
struct DragFile {
    directory: Option<PathBuf>,
    path: PathBuf,
    bytes: usize,
    ready: bool,
    used: bool,
    generation: u64,
    timer: Option<JoinHandle<()>>,
}

#[derive(Debug)]
struct ReleasingDragFile {
    file: DragFile,
    active: bool,
}

#[derive(Default)]
struct Inner {
    files: HashMap<FileDragHandle, DragFile>,
    releasing: HashMap<FileDragHandle, ReleasingDragFile>,
    pending_writes: usize,
    staged_bytes: usize,
    disposed: bool,
}

fn temporary_child(prefix: &str, temporary_directory: &std::path::Path) -> Result<PathBuf> {
    for _ in 0..100 {
        let serial = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = temporary_directory.join(format!("{prefix}{}-{}", std::process::id(), serial));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }
    Err(anyhow!("File drag temporary storage unavailable"))
}

/// Borrowed files are never deleted; temporary exports retain cleanup ownership
/// until removal succeeds.
pub struct DragFiles {
    temporary_directory: PathBuf,
    inner: Arc<Mutex<Inner>>,
    write_notify: Arc<dsh_prelude::tokio::sync::Notify>,
    release_notify: Arc<dsh_prelude::tokio::sync::Notify>,
}

impl DragFiles {
    pub fn new(temporary_directory: PathBuf) -> Self {
        Self {
            temporary_directory,
            inner: Arc::new(Mutex::new(Inner::default())),
            write_notify: Arc::new(dsh_prelude::tokio::sync::Notify::new()),
            release_notify: Arc::new(dsh_prelude::tokio::sync::Notify::new()),
        }
    }

    /// Prepare complete file bytes and return a task resolving to an opaque handle.
    /// Capacity is reserved synchronously, including incomplete writes.
    pub fn prepare(
        &self,
        bytes: Vec<u8>,
        naming: DragFileName,
    ) -> JoinHandle<Result<FileDragHandle>> {
        let reserve = {
            let mut inner = self.inner.lock().expect("drag files poisoned");
            if inner.disposed || bytes.len() > MAX_TOTAL_DRAG_FILE_BYTES - inner.staged_bytes {
                Err(anyhow!("File drag temporary storage unavailable"))
            } else {
                inner.staged_bytes += bytes.len();
                inner.pending_writes += 1;
                Ok(())
            }
        };
        if let Err(error) = reserve {
            return tokio::spawn(async move { Err(error) });
        }
        let name = resolve_drag_file_name(&naming);
        let root = self.temporary_directory.clone();
        let inner = Arc::clone(&self.inner);
        let release_notify = Arc::clone(&self.release_notify);
        let write_notify = Arc::clone(&self.write_notify);
        tokio::spawn(async move {
            let outcome = write_drag_file(root, inner.clone(), release_notify, bytes, name).await;
            inner.lock().expect("drag files poisoned").pending_writes -= 1;
            write_notify.notify_waiters();
            outcome
        })
    }

    /// Register an authorized source without owning its content.
    pub fn borrow(&self, path: PathBuf) -> Result<FileDragHandle> {
        let mut inner = self.inner.lock().expect("drag files poisoned");
        if inner.disposed {
            bail!("File transfer closed");
        }
        let handle = FileDragHandle(dsh_prelude::uuid::Uuid::new_v4().to_string());
        inner.files.insert(
            handle.clone(),
            DragFile {
                directory: None,
                path,
                bytes: 0,
                ready: true,
                used: false,
                generation: 0,
                timer: None,
            },
        );
        Ok(handle)
    }

    /// Resolve a ready owned path. First retained use starts the bounded OS-read grace period.
    pub fn take(&self, handle: &FileDragHandle, retain: bool) -> Option<PathBuf> {
        let (path, generation) = {
            let mut inner = self.inner.lock().expect("drag files poisoned");
            if inner.disposed {
                return None;
            }
            let file = inner.files.get_mut(handle)?;
            if !file.ready {
                return None;
            }
            if retain && !file.used {
                file.used = true;
                file.generation += 1;
                let generation = file.generation;
                let key = handle.to_owned();
                let weak = Arc::downgrade(&self.inner);
                let release_notify = Arc::clone(&self.release_notify);
                file.timer = Some(tokio::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(
                        DELIVERED_FILE_RETENTION_MS,
                    ))
                    .await;
                    if let Some(inner) = weak.upgrade() {
                        if let Err(error) =
                            remove_drag_file(&inner, &release_notify, &key, Some(generation)).await
                        {
                            dsh_prelude::tracing::error!(%error, "file drag removal failed");
                        }
                    }
                }));
                (file.path.clone(), generation)
            } else {
                (file.path.clone(), file.generation)
            }
        };
        let _ = generation;
        Some(path)
    }

    /// Release unused preparations immediately; used exports have a bounded read grace period.
    pub async fn release(&self, handle: &FileDragHandle) -> Result<()> {
        let unused = {
            let inner = self.inner.lock().expect("drag files poisoned");
            inner.files.get(handle).is_some_and(|file| !file.used)
        };
        if unused {
            remove_drag_file(&self.inner, &self.release_notify, handle, None).await?;
        }
        Ok(())
    }

    /// Stop preparation, await pending writes, and retry tracked removals before reporting failure.
    pub async fn dispose(&self) -> Result<()> {
        {
            let mut inner = self.inner.lock().expect("drag files poisoned");
            inner.disposed = true;
        }
        loop {
            let pending = self
                .inner
                .lock()
                .expect("drag files poisoned")
                .pending_writes;
            if pending == 0 {
                break;
            }
            self.write_notify.notified().await;
        }
        let mut first_error = None;
        loop {
            let handles: Vec<FileDragHandle> = {
                let inner = self.inner.lock().expect("drag files poisoned");
                inner
                    .files
                    .keys()
                    .chain(inner.releasing.keys())
                    .cloned()
                    .collect()
            };
            if handles.is_empty() {
                break;
            }
            let mut progressed = false;
            for handle in handles {
                match remove_drag_file(&self.inner, &self.release_notify, &handle, None).await {
                    Ok(()) => progressed = true,
                    Err(error) => {
                        if first_error.is_none() {
                            first_error = Some(error);
                        }
                    }
                }
            }
            let empty = self
                .inner
                .lock()
                .expect("drag files poisoned")
                .releasing
                .is_empty()
                && self
                    .inner
                    .lock()
                    .expect("drag files poisoned")
                    .files
                    .is_empty();
            if empty || !progressed {
                break;
            }
        }
        if let Some(error) = first_error {
            Err(error)
        } else {
            Ok(())
        }
    }
}

async fn write_drag_file(
    temporary_directory: PathBuf,
    inner: Arc<Mutex<Inner>>,
    release_notify: Arc<dsh_prelude::tokio::sync::Notify>,
    bytes: Vec<u8>,
    name: String,
) -> Result<FileDragHandle> {
    let byte_len = bytes.len();
    let directory = match temporary_child("dsh-file-drag-", &temporary_directory) {
        Ok(directory) => directory,
        Err(error) => {
            inner.lock().expect("drag files poisoned").staged_bytes -= byte_len;
            return Err(error);
        }
    };
    let handle = FileDragHandle(dsh_prelude::uuid::Uuid::new_v4().to_string());
    let path = directory.join(name);
    {
        inner.lock().expect("drag files poisoned").files.insert(
            handle.clone(),
            DragFile {
                directory: Some(directory.clone()),
                path: path.clone(),
                bytes: byte_len,
                ready: false,
                used: false,
                generation: 0,
                timer: None,
            },
        );
    }
    let write = async {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            options.mode(0o600);
        }
        let mut file = options.open(&path).await?;
        use dsh_prelude::tokio::io::AsyncWriteExt;
        file.write_all(&bytes).await?;
        file.flush().await?;
        Result::<()>::Ok(())
    }
    .await;
    let outcome = match write {
        Ok(()) => {
            let mut locked = inner.lock().expect("drag files poisoned");
            if locked.disposed {
                Err(anyhow!("File transfer closed"))
            } else {
                if let Some(file) = locked.files.get_mut(&handle) {
                    file.ready = true;
                }
                Ok(handle.clone())
            }
        }
        Err(error) => Err(error),
    };
    if outcome.is_err() {
        let _ = remove_drag_file(&inner, &release_notify, &handle, None).await;
    }
    outcome
}

#[derive(Clone)]
struct RemovalSnapshot {
    directory: Option<PathBuf>,
    bytes: usize,
}

async fn remove_drag_file(
    inner: &Arc<Mutex<Inner>>,
    release_notify: &Arc<dsh_prelude::tokio::sync::Notify>,
    handle: &FileDragHandle,
    generation: Option<u64>,
) -> Result<()> {
    let snapshot = loop {
        enum Step {
            Perform(RemovalSnapshot),
            Wait,
            Done,
        }
        let step = {
            let mut locked = inner.lock().expect("drag files poisoned");
            if let Some(existing) = locked.files.get(handle) {
                if generation.is_some_and(|generation| existing.generation != generation) {
                    Step::Done
                } else {
                    let mut file = locked.files.remove(handle).expect("file checked");
                    file.ready = false;
                    if let Some(timer) = file.timer.take() {
                        timer.abort();
                    }
                    let snapshot = RemovalSnapshot {
                        directory: file.directory.clone(),
                        bytes: file.bytes,
                    };
                    locked
                        .releasing
                        .insert(handle.to_owned(), ReleasingDragFile { file, active: true });
                    Step::Perform(snapshot)
                }
            } else if let Some(releasing) = locked.releasing.get_mut(handle) {
                if releasing.active {
                    Step::Wait
                } else {
                    releasing.active = true;
                    Step::Perform(RemovalSnapshot {
                        directory: releasing.file.directory.clone(),
                        bytes: releasing.file.bytes,
                    })
                }
            } else {
                Step::Done
            }
        };
        match step {
            Step::Perform(snapshot) => break snapshot,
            Step::Wait => release_notify.notified().await,
            Step::Done => return Ok(()),
        }
    };
    let outcome = if let Some(directory) = &snapshot.directory {
        match fs::remove_dir_all(directory).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    } else {
        Ok(())
    };
    let mut locked = inner.lock().expect("drag files poisoned");
    match outcome {
        Ok(()) => {
            locked.releasing.remove(handle);
            locked.staged_bytes = locked.staged_bytes.saturating_sub(snapshot.bytes);
            drop(locked);
            release_notify.notify_waiters();
            Ok(())
        }
        Err(error) => {
            if let Some(releasing) = locked.releasing.get_mut(handle) {
                releasing.active = false;
            }
            drop(locked);
            release_notify.notify_waiters();
            Err(error.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn naming(name: &str) -> DragFileName {
        DragFileName {
            name: Some(name.into()),
            media_type: "image/png".into(),
            output_extension: None,
        }
    }

    #[tokio::test]
    async fn exports_original_bytes_and_removes_on_dispose() {
        let root = std::env::temp_dir().join(format!("dsh-drag-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir(&root).unwrap();
        let store = DragFiles::new(root.clone());
        let handle = store
            .prepare(vec![137, 80, 78, 71], naming("../../original.png"))
            .await
            .unwrap()
            .unwrap();
        let path = store.take(&handle, true).unwrap();
        assert_eq!(path.file_name().unwrap(), "_.._original.png");
        assert_eq!(std::fs::read(&path).unwrap(), vec![137, 80, 78, 71]);
        store.release(&handle).await.unwrap();
        assert!(path.exists());
        store.dispose().await.unwrap();
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn rejects_after_dispose() {
        let root =
            std::env::temp_dir().join(format!("dsh-drag-test-dispose-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let store = DragFiles::new(root.clone());
        store.dispose().await.unwrap();
        assert!(
            store
                .prepare(vec![1], naming("x.png"))
                .await
                .unwrap()
                .is_err()
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
