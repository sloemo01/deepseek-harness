//! Bounded source admission, shared content conversion, and caller-owned output delivery.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use crate::units::u037a::sha256::{Sha256, hex};
use dsh_prelude::futures::future::BoxFuture;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json;
use dsh_prelude::tokio::sync::oneshot;
use dsh_prelude::tokio::task::JoinHandle;

use crate::units::u037a::cancel::{CancellationToken, cancelled_error};
use crate::units::u037a::config::Config;
use crate::units::u037a::errors::{OfficeKitError, OfficeKitErrorCode};
use crate::units::u037a::identity::{OfficeKitGeneration, OfficeKitKey};
use crate::units::u037a::types::{
    OfficeConversionFormat, OfficeImage, OfficeKitPriority, OfficeKitSource,
    OfficeRecalculationFormat,
};

/// Engine operation applied to one admitted source; its JSON form distinguishes cached outputs.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind", rename_all = "camelCase")]
pub enum OfficeOperation {
    #[serde(rename = "pdf")]
    Pdf,
    #[serde(rename = "images")]
    Images {
        #[serde(skip_serializing_if = "Option::is_none")]
        pages: Option<Vec<u32>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        sheet: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        range: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        dpi: Option<u32>,
        max_images: u64,
        max_pixels: u64,
        max_dimension: u64,
        max_bytes: u64,
    },
    #[serde(rename = "convert")]
    Convert {
        format: OfficeConversionFormat,
        #[serde(skip_serializing_if = "Option::is_none")]
        sheet: Option<String>,
    },
    #[serde(rename = "recalculate")]
    Recalculate { format: OfficeRecalculationFormat },
}

/// Complete engine output for one operation kind.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OfficeOperationOutput {
    Pdf {
        pdf: Vec<u8>,
        missing_fonts: Vec<String>,
    },
    Images {
        images: Vec<OfficeImage>,
        page_count: u64,
        dpi: u32,
        missing_fonts: Vec<String>,
    },
    File {
        data: Vec<u8>,
        page_count: Option<u64>,
        missing_fonts: Vec<String>,
    },
}

impl OfficeOperationOutput {
    /// The TypeScript discriminant for this output.
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Pdf { .. } => "pdf",
            Self::Images { .. } => "images",
            Self::File { .. } => "file",
        }
    }
}

/// Bytes a retained output occupies.
pub fn output_bytes(output: &OfficeOperationOutput) -> u64 {
    match output {
        OfficeOperationOutput::Pdf { pdf, .. } => pdf.len() as u64,
        OfficeOperationOutput::File { data, .. } => data.len() as u64,
        OfficeOperationOutput::Images { images, .. } => {
            images.iter().map(|image| image.png.len() as u64).sum()
        }
    }
}

/// One admitted operation on an authorized source.
#[derive(Clone, Debug)]
pub struct QueueRequest {
    pub extension: String,
    pub priority: OfficeKitPriority,
    pub source: OfficeKitSource,
    pub operation: OfficeOperation,
}

/// Engine-facing subset of the admitted request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EngineRequest {
    pub extension: String,
    pub operation: OfficeOperation,
}

/// Caller-owned output with its converter-owned identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QueueResult {
    pub output: OfficeOperationOutput,
    pub cache_key: OfficeKitKey,
    pub generation: OfficeKitGeneration,
}

/// Converter-owned complete output.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredOutput {
    pub output: OfficeOperationOutput,
    pub cache_key: OfficeKitKey,
    pub generation: OfficeKitGeneration,
}

impl StoredOutput {
    fn as_result(&self) -> QueueResult {
        self.clone().into()
    }
}

impl From<StoredOutput> for QueueResult {
    fn from(value: StoredOutput) -> Self {
        Self {
            output: value.output,
            cache_key: value.cache_key,
            generation: value.generation,
        }
    }
}

/// Conversion executor used after a source has been admitted and read.
pub type Convert = Arc<
    dyn Fn(
            Vec<u8>,
            EngineRequest,
            CancellationToken,
        ) -> BoxFuture<'static, Result<OfficeOperationOutput, OfficeKitError>>
        + Send
        + Sync,
>;

type ReaderLocation = Arc<Mutex<(usize, u64)>>;

struct Reader {
    source: String,
    priority: OfficeKitPriority,
    sender: Option<oneshot::Sender<Result<StoredOutput, OfficeKitError>>>,
    location: ReaderLocation,
}

struct Job {
    request: QueueRequest,
    operation: String,
    controller: CancellationToken,
    readers: HashMap<u64, Reader>,
    sources: HashSet<String>,
    priority: OfficeKitPriority,
    state: JobState,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum JobState {
    Queued,
    Running,
    Finished,
}

struct QueueState {
    ready: VecDeque<(OfficeKitKey, StoredOutput)>,
    aliases: VecDeque<(String, OfficeKitKey)>,
    sources: HashMap<String, usize>,
    digests: HashMap<OfficeKitKey, usize>,
    queue: Vec<usize>,
    tasks: Vec<JoinHandle<()>>,
    jobs: HashMap<usize, Arc<Mutex<Job>>>,
    cached_bytes: u64,
    source_bytes: u64,
    running: u64,
    background: u64,
    readers: u64,
    disposed: bool,
    next_job: usize,
    next_reader: u64,
}

impl Default for QueueState {
    fn default() -> Self {
        Self {
            ready: VecDeque::new(),
            aliases: VecDeque::new(),
            sources: HashMap::new(),
            digests: HashMap::new(),
            queue: Vec::new(),
            tasks: Vec::new(),
            jobs: HashMap::new(),
            cached_bytes: 0,
            source_bytes: 0,
            running: 0,
            background: 0,
            readers: 0,
            disposed: false,
            next_job: 1,
            next_reader: 1,
        }
    }
}

fn busy() -> OfficeKitError {
    OfficeKitError::new(
        OfficeKitErrorCode::Busy,
        "The document converter has reached its admission limit.",
    )
}

fn unavailable() -> OfficeKitError {
    OfficeKitError::new(
        OfficeKitErrorCode::Unavailable,
        "The document converter is unavailable.",
    )
}

fn reservation(job: &Job, config: &Config) -> u64 {
    job.request
        .source
        .bytes
        .unwrap_or(config.max_input_bytes)
        .max(1)
}

fn source_alias(request: &QueueRequest, operation: &str) -> String {
    serde_json::json!([
        request.source.key.as_str(),
        request.source.version,
        request.extension,
        operation
    ])
    .to_string()
}

fn touch_ready(state: &mut QueueState, key: &OfficeKitKey) -> Option<StoredOutput> {
    let index = state
        .ready
        .iter()
        .position(|(candidate, _)| candidate == key)?;
    let (_, stored) = state.ready.remove(index)?;
    state.ready.push_back((key.clone(), stored.clone()));
    Some(stored)
}

fn touch_alias(state: &mut QueueState, source: &str, key: &OfficeKitKey) {
    if let Some(index) = state
        .aliases
        .iter()
        .position(|(candidate, _)| candidate == source)
    {
        state.aliases.remove(index);
    }
    state.aliases.push_back((source.to_owned(), key.clone()));
}

fn remove_ready_at(state: &mut QueueState, index: usize) {
    if let Some((key, oldest)) = state.ready.remove(index) {
        state.cached_bytes = state
            .cached_bytes
            .saturating_sub(output_bytes(&oldest.output));
        state.aliases.retain(|(_, digest)| digest != &key);
    }
}

enum Admission {
    Cached(StoredOutput),
    Queued {
        receiver: oneshot::Receiver<Result<StoredOutput, OfficeKitError>>,
        location: ReaderLocation,
    },
}

/// One converter generation owns every queued source, conversion, reader, and retained output.
pub struct ConversionQueue {
    config: Config,
    generation: OfficeKitGeneration,
    convert: Convert,
    state: Arc<Mutex<QueueState>>,
}

impl ConversionQueue {
    /// Create a conversion queue for one provider generation.
    pub fn new(config: Config, generation: OfficeKitGeneration, convert: Convert) -> Self {
        Self {
            config,
            generation,
            convert,
            state: Arc::new(Mutex::new(QueueState::default())),
        }
    }

    /// Admit metadata before loading source bytes and share conversion across authorized readers.
    pub async fn read(
        &self,
        request: QueueRequest,
        signal: Option<CancellationToken>,
    ) -> Result<QueueResult, OfficeKitError> {
        if let Some(signal) = &signal {
            signal.throw_if_cancelled()?;
        }
        let admission = self.admit(request)?;
        let (mut receiver, location) = match admission {
            Admission::Cached(stored) => return Ok(stored.as_result()),
            Admission::Queued { receiver, location } => (receiver, location),
        };
        if let Some(signal) = signal {
            dsh_prelude::tokio::select! {
                received = &mut receiver => {
                    received
                        .map_err(|_| cancelled_error())
                        .and_then(|value| value)
                        .map(|stored| stored.as_result())
                }
                _ = signal.cancelled() => {
                    self.release_reader(&location);
                    self.drain();
                    Err(cancelled_error())
                }
            }
        } else {
            receiver
                .await
                .map_err(|_| cancelled_error())
                .and_then(|value| value)
                .map(|stored| stored.as_result())
        }
    }

    /// Cancel all readers and wait until reads, conversions, and scratch cleanup finish.
    pub async fn dispose(&self) {
        let tasks = {
            let mut state = self.state.lock().expect("conversion queue poisoned");
            state.disposed = true;
            let jobs: Vec<Arc<Mutex<Job>>> = state.jobs.values().cloned().collect();
            for job in jobs {
                Self::fail_job_locked(&mut state, &job, unavailable());
            }
            state.ready.clear();
            state.aliases.clear();
            state.cached_bytes = 0;
            std::mem::take(&mut state.tasks)
        };
        for task in tasks {
            let _ = task.await;
        }
    }

    fn admit(&self, request: QueueRequest) -> Result<Admission, OfficeKitError> {
        let mut state = self.state.lock().expect("conversion queue poisoned");
        if state.disposed {
            return Err(unavailable());
        }
        if request
            .source
            .bytes
            .is_some_and(|bytes| bytes > self.config.max_input_bytes)
        {
            return Err(OfficeKitError::new(
                OfficeKitErrorCode::InputTooLarge,
                "The Office source exceeds maxInputBytes.",
            ));
        }
        let operation = serde_json::to_string(&request.operation).map_err(|error| {
            OfficeKitError::with_cause(
                OfficeKitErrorCode::InvalidRequest,
                "The Office operation could not be encoded.",
                error,
            )
        })?;
        let source = source_alias(&request, &operation);
        if let Some(key) = state
            .aliases
            .iter()
            .find(|(candidate, _)| candidate == &source)
            .map(|(_, key)| key.clone())
        {
            if let Some(stored) = touch_ready(&mut state, &key) {
                touch_alias(&mut state, &source, &key);
                return Ok(Admission::Cached(stored));
            }
        }
        let reader_limit = if request.priority == OfficeKitPriority::Background {
            self.config.max_readers.saturating_sub(1)
        } else {
            self.config.max_readers
        };
        if state.readers >= reader_limit {
            return Err(busy());
        }
        if request.priority == OfficeKitPriority::Background
            && self.config.max_background_conversions == 0
        {
            return Err(busy());
        }

        let mut job_id = state.sources.get(&source).copied();
        if job_id.is_none() {
            if state.queue.len() as u64 >= self.config.max_queued_jobs {
                let obsolete = if request.priority == OfficeKitPriority::Foreground {
                    state.queue.iter().copied().find(|id| {
                        state.jobs.get(id).is_some_and(|job| {
                            job.lock().expect("job poisoned").priority
                                == OfficeKitPriority::Background
                        })
                    })
                } else {
                    None
                };
                let Some(obsolete) = obsolete else {
                    return Err(busy());
                };
                let job = state
                    .jobs
                    .get(&obsolete)
                    .cloned()
                    .expect("queued job exists");
                Self::fail_job_locked(&mut state, &job, busy());
            }
            state.next_job += 1;
            let id = state.next_job;
            let job = Arc::new(Mutex::new(Job {
                request: request.clone(),
                operation,
                controller: CancellationToken::new(),
                readers: HashMap::new(),
                sources: HashSet::from([source.clone()]),
                priority: request.priority,
                state: JobState::Queued,
            }));
            state.sources.insert(source.clone(), id);
            state.jobs.insert(id, Arc::clone(&job));
            state.queue.push(id);
            job_id = Some(id);
        }
        let job_id = job_id.expect("job admitted");
        let job = state
            .jobs
            .get(&job_id)
            .cloned()
            .expect("admitted job exists");
        if request.priority == OfficeKitPriority::Foreground {
            job.lock().expect("job poisoned").priority = OfficeKitPriority::Foreground;
        }
        state.next_reader += 1;
        let reader_id = state.next_reader;
        let (sender, receiver) = oneshot::channel();
        let location = Arc::new(Mutex::new((job_id, reader_id)));
        job.lock().expect("job poisoned").readers.insert(
            reader_id,
            Reader {
                source: source.clone(),
                priority: request.priority,
                sender: Some(sender),
                location: Arc::clone(&location),
            },
        );
        state.readers += 1;
        drop(state);
        self.drain();
        Ok(Admission::Queued { receiver, location })
    }

    fn release_reader(&self, location: &ReaderLocation) {
        let mut state = self.state.lock().expect("conversion queue poisoned");
        let (job_id, reader_id) = *location.lock().expect("reader location poisoned");
        let Some(job) = state.jobs.get(&job_id).cloned() else {
            return;
        };
        let empty = {
            let mut job = job.lock().expect("job poisoned");
            if Self::release_reader_locked(&mut state, &mut job, job_id, reader_id).is_some() {
                job.readers.is_empty()
            } else {
                false
            }
        };
        if empty {
            Self::cancel_job_locked(&mut state, &job, job_id);
        }
    }

    fn release_reader_locked(
        state: &mut QueueState,
        job: &mut Job,
        job_id: usize,
        reader_id: u64,
    ) -> Option<Reader> {
        let reader = job.readers.remove(&reader_id)?;
        if job.state == JobState::Queued {
            job.priority = if job
                .readers
                .values()
                .any(|other| other.priority == OfficeKitPriority::Foreground)
            {
                OfficeKitPriority::Foreground
            } else {
                OfficeKitPriority::Background
            };
        }
        if !job
            .readers
            .values()
            .any(|other| other.source == reader.source)
        {
            job.sources.remove(&reader.source);
            if state
                .sources
                .get(&reader.source)
                .is_some_and(|owner| *owner == job_id)
            {
                state.sources.remove(&reader.source);
            }
        }
        state.readers = state.readers.saturating_sub(1);
        Some(reader)
    }

    fn cancel_job_locked(state: &mut QueueState, job: &Arc<Mutex<Job>>, job_id: usize) {
        job.lock().expect("job poisoned").controller.cancel();
        let mut job = job.lock().expect("job poisoned");
        if job.state == JobState::Queued {
            if let Some(index) = state
                .queue
                .iter()
                .position(|candidate| *candidate == job_id)
            {
                state.queue.remove(index);
            }
            job.state = JobState::Finished;
            drop(job);
            state.jobs.remove(&job_id);
        }
    }

    fn fail_job_locked(state: &mut QueueState, job: &Arc<Mutex<Job>>, error: OfficeKitError) {
        let (senders, job_id) = {
            let mut job_mut = job.lock().expect("job poisoned");
            let ids: Vec<u64> = job_mut.readers.keys().copied().collect();
            let mut senders = Vec::new();
            let job_id = state
                .jobs
                .iter()
                .find_map(|(id, candidate)| Arc::ptr_eq(candidate, job).then_some(*id))
                .unwrap_or_default();
            for id in ids {
                if let Some(mut reader) =
                    Self::release_reader_locked(state, &mut job_mut, job_id, id)
                {
                    if let Some(sender) = reader.sender.take() {
                        senders.push(sender);
                    }
                }
            }
            (senders, job_id)
        };
        for sender in senders {
            let _ = sender.send(Err(error.clone()));
        }
        Self::cancel_job_locked(state, job, job_id);
    }

    fn drain(&self) {
        let mut state = self.state.lock().expect("conversion queue poisoned");
        state.tasks.retain(|task| !task.is_finished());
        while !state.disposed && state.running < self.config.max_concurrent_conversions {
            let foreground_waiting = state.queue.iter().any(|id| {
                state.jobs.get(id).is_some_and(|job| {
                    job.lock().expect("job poisoned").priority == OfficeKitPriority::Foreground
                })
            });
            let selected = state.queue.iter().copied().find(|id| {
                let Some(job) = state.jobs.get(id) else {
                    return false;
                };
                let job = job.lock().expect("job poisoned");
                let eligible = state.source_bytes + reservation(&job, &self.config)
                    <= self.config.max_source_bytes
                    && (job.priority == OfficeKitPriority::Foreground
                        || state.background
                            < self.config.max_background_conversions.min(
                                (self.config.max_concurrent_conversions.saturating_sub(1)).max(1),
                            ));
                (!foreground_waiting || job.priority == OfficeKitPriority::Foreground) && eligible
            });
            let Some(job_id) = selected else {
                return;
            };
            state.queue.retain(|id| *id != job_id);
            let job = state.jobs.get(&job_id).cloned().expect("queued job exists");
            let (background, reserved) = {
                let mut job_mut = job.lock().expect("job poisoned");
                job_mut.state = JobState::Running;
                (
                    job_mut.priority == OfficeKitPriority::Background,
                    reservation(&job_mut, &self.config),
                )
            };
            state.running += 1;
            if background {
                state.background += 1;
            }
            state.source_bytes += reserved;
            let queue = self.clone_for_task();
            let task = dsh_prelude::tokio::spawn(async move {
                let result = queue.execute(job_id, Arc::clone(&job), reserved).await;
                let mut state = queue.state.lock().expect("conversion queue poisoned");
                if let Err(error) = result {
                    ConversionQueue::fail_job_locked(&mut state, &job, error);
                }
                state.running = state.running.saturating_sub(1);
                if background {
                    state.background = state.background.saturating_sub(1);
                }
                state.source_bytes = state.source_bytes.saturating_sub(reserved);
                job.lock().expect("job poisoned").state = JobState::Finished;
                state.jobs.remove(&job_id);
                drop(state);
                queue.drain();
            });
            state.tasks.push(task);
        }
    }

    fn clone_for_task(&self) -> Self {
        Self {
            config: self.config.clone(),
            generation: self.generation.clone(),
            convert: Arc::clone(&self.convert),
            state: Arc::clone(&self.state),
        }
    }

    async fn execute(
        &self,
        job_id: usize,
        job: Arc<Mutex<Job>>,
        reserved: u64,
    ) -> Result<(), OfficeKitError> {
        let (signal, source, expected_version, extension, operation_json, engine_request) = {
            let job = job.lock().expect("job poisoned");
            (
                job.controller.clone(),
                job.request.source.clone(),
                job.request.source.version.clone(),
                job.request.extension.clone(),
                job.operation.clone(),
                EngineRequest {
                    extension: job.request.extension.clone(),
                    operation: job.request.operation.clone(),
                },
            )
        };
        signal.throw_if_cancelled()?;
        let input = source.read(signal.clone(), reserved).await?;
        signal.throw_if_cancelled()?;
        if input.version != expected_version {
            return Err(OfficeKitError::new(
                OfficeKitErrorCode::SourceChanged,
                "The source changed while waiting for conversion.",
            ));
        }
        if input.bytes.len() as u64 > reserved {
            return Err(OfficeKitError::new(
                OfficeKitErrorCode::InputTooLarge,
                "The source exceeds its reserved read capacity.",
            ));
        }
        let mut hasher = Sha256::new();
        hasher.update(extension.as_bytes());
        hasher.update(&[0]);
        hasher.update(operation_json.as_bytes());
        hasher.update(&[0]);
        hasher.update(&input.bytes);
        let digest = hex(&hasher.finalize());
        let key = OfficeKitKey::new(format!("{}:{}", self.generation.as_str(), digest));

        if let Some(cached) = {
            let mut state = self.state.lock().expect("conversion queue poisoned");
            touch_ready(&mut state, &key)
        } {
            let mut state = self.state.lock().expect("conversion queue poisoned");
            Self::finish_job_locked(
                &mut state,
                &job,
                job_id,
                &cached,
                self.config.max_source_entries,
            );
            return Ok(());
        }

        let existing = {
            let state = self.state.lock().expect("conversion queue poisoned");
            state.digests.get(&key).copied().and_then(|existing_id| {
                state.jobs.get(&existing_id).and_then(|existing| {
                    (!existing
                        .lock()
                        .expect("job poisoned")
                        .controller
                        .is_cancelled())
                    .then_some((existing_id, Arc::clone(existing)))
                })
            })
        };
        if let Some((existing_id, existing)) = existing {
            let mut state = self.state.lock().expect("conversion queue poisoned");
            let mut follower = job.lock().expect("job poisoned");
            let mut leader = existing.lock().expect("job poisoned");
            if follower.priority == OfficeKitPriority::Foreground {
                leader.priority = OfficeKitPriority::Foreground;
            }
            let ids: Vec<u64> = follower.readers.keys().copied().collect();
            for reader_id in ids {
                if let Some(reader) = follower.readers.remove(&reader_id) {
                    *reader.location.lock().expect("reader location poisoned") =
                        (existing_id, reader_id);
                    leader.readers.insert(reader_id, reader);
                }
            }
            for source in follower.sources.drain() {
                leader.sources.insert(source.clone());
                state.sources.insert(source, existing_id);
            }
            drop(leader);
            drop(follower);
            return Ok(());
        }

        {
            let mut state = self.state.lock().expect("conversion queue poisoned");
            state.digests.insert(key.clone(), job_id);
        }
        let converted = (self.convert)(input.bytes, engine_request, signal.clone()).await;
        {
            let mut state = self.state.lock().expect("conversion queue poisoned");
            if state
                .digests
                .get(&key)
                .is_some_and(|owner| *owner == job_id)
            {
                state.digests.remove(&key);
            }
        }
        signal.throw_if_cancelled()?;
        let converted = converted?;
        let stored = StoredOutput {
            output: converted,
            cache_key: key,
            generation: self.generation.clone(),
        };
        let mut state = self.state.lock().expect("conversion queue poisoned");
        self.retain_locked(&mut state, &stored);
        Self::finish_job_locked(
            &mut state,
            &job,
            job_id,
            &stored,
            self.config.max_source_entries,
        );
        Ok(())
    }

    fn finish_job_locked(
        state: &mut QueueState,
        job: &Arc<Mutex<Job>>,
        job_id: usize,
        result: &StoredOutput,
        max_source_entries: u64,
    ) {
        let (sources, senders) = {
            let mut job_mut = job.lock().expect("job poisoned");
            for source in &job_mut.sources {
                state.sources.remove(source);
            }
            let cached = state.ready.iter().any(|(key, _)| key == &result.cache_key);
            if cached {
                for source in &job_mut.sources {
                    touch_alias(state, source, &result.cache_key);
                    while state.aliases.len() as u64 > max_source_entries {
                        state.aliases.pop_front();
                    }
                }
            }
            let ids: Vec<u64> = job_mut.readers.keys().copied().collect();
            let mut senders = Vec::new();
            for id in ids {
                if let Some(mut reader) =
                    Self::release_reader_locked(state, &mut job_mut, job_id, id)
                {
                    if let Some(sender) = reader.sender.take() {
                        senders.push(sender);
                    }
                }
            }
            (job_mut.sources.clone(), senders)
        };
        let _ = sources;
        for sender in senders {
            let _ = sender.send(Ok(result.clone()));
        }
    }

    fn retain_locked(&self, state: &mut QueueState, result: &StoredOutput) {
        let bytes = output_bytes(&result.output);
        if bytes > self.config.max_cached_bytes {
            return;
        }
        while state.ready.len() as u64 >= self.config.max_cached_entries
            || state.cached_bytes + bytes > self.config.max_cached_bytes
        {
            if state.ready.is_empty() {
                break;
            }
            remove_ready_at(state, 0);
        }
        state
            .ready
            .push_back((result.cache_key.clone(), result.clone()));
        state.cached_bytes += bytes;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use dsh_prelude::futures::future::BoxFuture;

    use super::{ConversionQueue, Convert, OfficeOperation, OfficeOperationOutput, QueueRequest};
    use crate::units::u037a::config::Config;
    use crate::units::u037a::errors::OfficeKitErrorCode;
    use crate::units::u037a::identity::{office_kit_generation, office_source_key};
    use crate::units::u037a::types::{OfficeKitPriority, OfficeKitSource, OfficeSourceRead};

    fn source(
        bytes: &'static [u8],
        version: &'static str,
        reads: Arc<AtomicU64>,
    ) -> OfficeKitSource {
        OfficeKitSource::new(
            office_source_key("scope:path"),
            version,
            Some(bytes.len() as u64),
            Arc::new(move |_signal, _max| {
                reads.fetch_add(1, Ordering::SeqCst);
                Box::pin(async move {
                    Ok(OfficeSourceRead {
                        bytes: bytes.to_vec(),
                        version: version.to_owned(),
                    })
                })
                    as BoxFuture<
                        'static,
                        Result<OfficeSourceRead, crate::units::u037a::OfficeKitError>,
                    >
            }),
        )
    }

    fn converter(calls: Arc<AtomicU64>) -> Convert {
        Arc::new(move |bytes, _request, _signal| {
            calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                Ok(OfficeOperationOutput::Pdf {
                    pdf: bytes,
                    missing_fonts: vec![],
                })
            })
                as BoxFuture<
                    'static,
                    Result<OfficeOperationOutput, crate::units::u037a::OfficeKitError>,
                >
        })
    }

    fn request(source: OfficeKitSource) -> QueueRequest {
        QueueRequest {
            extension: "docx".to_owned(),
            priority: OfficeKitPriority::Foreground,
            source,
            operation: OfficeOperation::Pdf,
        }
    }

    #[test]
    fn queue_shares_conversion_and_reuses_cached_content() {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let reads = Arc::new(AtomicU64::new(0));
                let calls = Arc::new(AtomicU64::new(0));
                let queue = Arc::new(ConversionQueue::new(
                    Config::default(),
                    office_kit_generation("generation"),
                    converter(Arc::clone(&calls)),
                ));
                let first = {
                    let queue = Arc::clone(&queue);
                    let reads = Arc::clone(&reads);
                    dsh_prelude::tokio::spawn(async move {
                        queue.read(request(source(b"same", "1", reads)), None).await
                    })
                };
                let second = queue
                    .read(request(source(b"same", "1", Arc::clone(&reads))), None)
                    .await
                    .unwrap();
                let first = first.await.unwrap().unwrap();
                assert_eq!(first.output, second.output);
                assert_eq!(first.cache_key, second.cache_key);
                assert_eq!(calls.load(Ordering::SeqCst), 1);

                let cached = queue
                    .read(request(source(b"same", "1", Arc::clone(&reads))), None)
                    .await
                    .unwrap();
                assert_eq!(cached.cache_key, first.cache_key);
                assert_eq!(calls.load(Ordering::SeqCst), 1);
                queue.dispose().await;
            });
    }

    #[test]
    fn queue_rejects_changed_source_version() {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let reads = Arc::new(AtomicU64::new(0));
                let changing = OfficeKitSource::new(
                    office_source_key("scope:path"),
                    "before",
                    Some(1),
                    Arc::new(move |_signal, _max| {
                        Box::pin(async move {
                            Ok(OfficeSourceRead {
                                bytes: b"x".to_vec(),
                                version: "after".to_owned(),
                            })
                        })
                            as BoxFuture<
                                'static,
                                Result<OfficeSourceRead, crate::units::u037a::OfficeKitError>,
                            >
                    }),
                );
                let queue = ConversionQueue::new(
                    Config::default(),
                    office_kit_generation("generation"),
                    converter(Arc::new(AtomicU64::new(0))),
                );
                let error = queue.read(request(changing), None).await.unwrap_err();
                assert_eq!(error.code(), OfficeKitErrorCode::SourceChanged);
                let _ = reads;
                queue.dispose().await;
            });
    }
}
