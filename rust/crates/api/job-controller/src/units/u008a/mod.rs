//! Migration unit `u008a` for `packages/api/job-controller`.
//!
//! Implements the job wire vocabulary, roster/observation stream algorithms,
//! output frame byte budgeting, cancellation waiters, and the React-free client
//! roster/output projection behind a narrow job-registry facade.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use dsh_prelude::serde::{Deserialize, Serialize};
use futures::Stream;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

pub type JobId = String;
pub type SessionId = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    Running,
    Stopping,
    Completed,
    Killed,
    Failed,
}
impl JobStatus {
    pub fn terminal(self) -> bool {
        !matches!(self, Self::Running | Self::Stopping)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobChannel {
    Stdout,
    Stderr,
    Log,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobChunk {
    pub at: u64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<JobChannel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap_before: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobOutputCoordinates {
    pub total: u64,
    pub earliest: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spill_paths: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobView {
    pub id: JobId,
    pub kind: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<SessionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_limit_bytes: Option<u64>,
    pub status: JobStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub started_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    pub output: JobOutputCoordinates,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobListRequest {
    pub session_id: SessionId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum JobListFrame {
    Rows { jobs: Vec<JobView> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobKillRequest {
    pub session_id: SessionId,
    pub job_id: JobId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "kebab-case")]
pub enum JobKillValue {
    Requested,
    AlreadyFinished,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobFollowRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
    pub job_id: JobId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum JobFollowFrame {
    Opened {
        job: Box<JobView>,
        from: u64,
    },
    Output {
        chunks: Vec<JobChunk>,
        next: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lossy: Option<bool>,
    },
    Status {
        job: Box<JobView>,
    },
}

/// Non-consuming ring read used by observation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobRingRead {
    pub chunks: Vec<JobChunk>,
    pub next: u64,
    pub lossy: bool,
}

/// Registry event projection needed by the controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobRegistryEvent {
    Output { id: JobId },
    Changed { job: JobView },
    Removed { job: JobView },
}

/// Narrow facade over the jobs-unit registry. Reads are projections and never
/// consume model-facing cursors or notices.
pub trait JobRegistryFacade: Send + Sync {
    fn list(&self, session_id: &str) -> Vec<JobView>;
    fn get(&self, id: &str, session_id: Option<&str>) -> Result<JobView, String>;
    fn read_at(
        &self,
        id: &str,
        offset: u64,
        session_id: Option<&str>,
    ) -> Result<JobRingRead, String>;
    fn subscribe(&self) -> broadcast::Receiver<JobRegistryEvent>;
    fn kill(&self, session_id: &str, id: &str) -> Result<JobKillValue, String>;
}

#[derive(Debug, Clone, Copy)]
pub struct RowsOptions {
    pub flush_ms: u64,
}
#[derive(Debug, Clone, Copy)]
pub struct ObserveJobOptions {
    pub flush_ms: u64,
    pub max_frame_bytes: usize,
}

async fn sleep(ms: u64, signal: &CancellationToken) -> bool {
    tokio::select! {
        _ = tokio::time::sleep(std::time::Duration::from_millis(ms)) => true,
        _ = signal.cancelled() => false,
    }
}

/// Stream the jobs one session can see, whole-set replacement after lifecycle
/// commits. Output events intentionally never refresh the roster.
pub fn stream_job_rows(
    registry: Arc<dyn JobRegistryFacade>,
    request: JobListRequest,
    options: RowsOptions,
    signal: CancellationToken,
) -> impl Stream<Item = JobListFrame> + Send + 'static {
    let mut events = registry.subscribe();
    async_stream::stream! {
        if signal.is_cancelled() { return; }
        yield JobListFrame::Rows { jobs: registry.list(&request.session_id) };
        loop {
            let relevant = loop {
                let received = tokio::select! {
                    _ = signal.cancelled() => return,
                    received = events.recv() => received,
                };
                match received {
                    Ok(JobRegistryEvent::Output { .. }) => continue,
                    Ok(JobRegistryEvent::Changed { job }) | Ok(JobRegistryEvent::Removed { job }) => {
                        if job.owner.as_deref().is_none_or(|owner| owner == request.session_id) { break true; }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => break true,
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            };
            if !relevant || !sleep(options.flush_ms, &signal).await { return; }
            yield JobListFrame::Rows { jobs: registry.list(&request.session_id) };
        }
    }
}

/// Split one read into output frames along the soft per-frame byte budget.
pub fn output_frames(
    chunks: Vec<JobChunk>,
    next: u64,
    lossy: bool,
    max_frame_bytes: usize,
) -> Vec<JobFollowFrame> {
    let mut out = Vec::new();
    let mut batch = Vec::new();
    let mut batch_bytes = 0usize;
    let mut flagged_lossy = lossy;
    for chunk in chunks {
        batch_bytes += chunk.text.len();
        batch.push(chunk);
        if batch_bytes >= max_frame_bytes {
            let end = batch
                .last()
                .map(|last| last.at + last.text.len() as u64)
                .unwrap_or(next);
            out.push(JobFollowFrame::Output {
                chunks: std::mem::take(&mut batch),
                next: end,
                lossy: flagged_lossy.then_some(true),
            });
            flagged_lossy = false;
            batch_bytes = 0;
        }
    }
    if !batch.is_empty() || flagged_lossy {
        out.push(JobFollowFrame::Output {
            chunks: batch,
            next,
            lossy: flagged_lossy.then_some(true),
        });
    }
    out
}

/// Stream one job's retained output: opened anchor, coalesced output, terminal status.
pub fn observe_job_output(
    registry: Arc<dyn JobRegistryFacade>,
    request: JobFollowRequest,
    options: ObserveJobOptions,
    signal: CancellationToken,
) -> impl Stream<Item = Result<JobFollowFrame, String>> + Send + 'static {
    let mut events = registry.subscribe();
    async_stream::stream! {
        if let Some(from) = request.from && from > i64::MAX as u64 {
            yield Err(format!("invalid observe offset: expected a non-negative safe integer, got {from}"));
            return;
        }
        if signal.is_cancelled() { return; }
        let id = request.job_id.clone();
        let session = request.session_id.clone();
        let mut removed: Option<JobView> = None;
        let mut job = match registry.get(&id, session.as_deref()) {
            Ok(job) => job,
            Err(error) => { yield Err(error); return; }
        };
        let mut cursor = request.from.unwrap_or(job.output.earliest);
        yield Ok(JobFollowFrame::Opened { job: Box::new(job.clone()), from: cursor });
        while !signal.is_cancelled() {
            if let Some(job) = removed.take() {
                yield Ok(JobFollowFrame::Status { job: Box::new(job) });
                return;
            }
            match registry.read_at(&id, cursor, session.as_deref()) {
                Ok(read) => {
                    if !read.chunks.is_empty() || read.lossy {
                        for frame in output_frames(read.chunks, read.next, read.lossy, options.max_frame_bytes) {
                            yield Ok(frame);
                        }
                    }
                    cursor = read.next;
                }
                Err(error) => { yield Err(error); return; }
            }
            job = match registry.get(&id, session.as_deref()) {
                Ok(job) => job,
                Err(error) => { yield Err(error); return; }
            };
            if job.status.terminal() && cursor >= job.output.total {
                yield Ok(JobFollowFrame::Status { job: Box::new(job) });
                return;
            }
            loop {
                let received = tokio::select! {
                    _ = signal.cancelled() => return,
                    received = events.recv() => received,
                };
                match received {
                    Ok(JobRegistryEvent::Output { id: changed }) if changed == id => break,
                    Ok(JobRegistryEvent::Changed { job: changed }) if changed.id == id => break,
                    Ok(JobRegistryEvent::Removed { job: gone }) if gone.id == id => {
                        removed = Some(gone);
                        break;
                    }
                    Ok(_) => continue,
                    Err(broadcast::error::RecvError::Lagged(_)) => break,
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
            if !sleep(options.flush_ms, &signal).await { return; }
        }
    }
}

pub const RENDER_TAIL_LIMIT: usize = 128 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedJob {
    pub job_id: JobId,
    pub text: String,
    pub gap_before: bool,
    pub streaming: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct JobsSnapshot {
    pub rows: HashMap<String, Vec<JobView>>,
    pub observed: HashMap<String, ObservedJob>,
}

#[derive(Default)]
struct JobsMutable {
    rows: HashMap<String, Vec<JobView>>,
    observed: HashMap<String, (ObservedJob, Option<u64>)>,
}

/// React-free client job state: per-session rosters plus bounded accumulated output tails.
pub struct ClientJobsModel {
    mutable: Mutex<JobsMutable>,
    listeners: Mutex<Vec<Arc<dyn Fn() + Send + Sync>>>,
}

impl Default for ClientJobsModel {
    fn default() -> Self {
        Self::new()
    }
}

impl ClientJobsModel {
    pub fn new() -> Self {
        Self {
            mutable: Mutex::new(JobsMutable::default()),
            listeners: Mutex::new(Vec::new()),
        }
    }
    pub fn snapshot(&self) -> JobsSnapshot {
        let state = self.mutable.lock().expect("jobs model poisoned");
        JobsSnapshot {
            rows: state.rows.clone(),
            observed: state
                .observed
                .iter()
                .map(|(id, (view, _))| (id.clone(), view.clone()))
                .collect(),
        }
    }
    pub fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) {
        self.listeners
            .lock()
            .expect("jobs listeners poisoned")
            .push(listener);
    }
    fn changed(&self) {
        for listener in self
            .listeners
            .lock()
            .expect("jobs listeners poisoned")
            .clone()
        {
            listener();
        }
    }
    pub fn rows_replaced(&self, session_id: &str, jobs: Vec<JobView>) {
        let mut state = self.mutable.lock().expect("jobs model poisoned");
        if jobs.is_empty() {
            if state.rows.remove(session_id).is_none() {
                return;
            }
        } else {
            state.rows.insert(session_id.into(), jobs);
        }
        drop(state);
        self.changed();
    }
    pub fn rows_dropped(&self, session_id: &str) {
        if self
            .mutable
            .lock()
            .expect("jobs model poisoned")
            .rows
            .remove(session_id)
            .is_some()
        {
            self.changed();
        }
    }
    pub fn cursor_of(&self, id: &str) -> Option<u64> {
        self.mutable
            .lock()
            .expect("jobs model poisoned")
            .observed
            .get(id)
            .and_then(|(_, cursor)| *cursor)
    }
    pub fn observe_opened(&self, id: &str, job: &JobView, from: u64) {
        let mut state = self.mutable.lock().expect("jobs model poisoned");
        let existing = state.observed.get(id);
        let fresh_past_head = existing.is_none_or(|(view, _)| view.text.is_empty()) && from > 0;
        let (text, prior_gap) = existing
            .map(|(view, _)| (view.text.clone(), view.gap_before))
            .unwrap_or_default();
        state.observed.insert(
            id.into(),
            (
                ObservedJob {
                    job_id: id.into(),
                    text,
                    gap_before: prior_gap || from < job.output.earliest || fresh_past_head,
                    streaming: true,
                    error: None,
                },
                Some(from),
            ),
        );
        drop(state);
        self.changed();
    }
    pub fn observe_output(&self, id: &str, chunks: &[JobChunk], next: u64, lossy: bool) {
        let mut state = self.mutable.lock().expect("jobs model poisoned");
        let Some((view, cursor)) = state.observed.get_mut(id) else {
            return;
        };
        view.text.push_str(
            &chunks
                .iter()
                .map(|chunk| chunk.text.as_str())
                .collect::<String>(),
        );
        view.gap_before |= lossy || chunks.iter().any(|chunk| chunk.gap_before == Some(true));
        if view.text.len() > RENDER_TAIL_LIMIT {
            let mut cut = view.text.len() - RENDER_TAIL_LIMIT;
            while !view.text.is_char_boundary(cut) {
                cut += 1;
            }
            view.text.drain(..cut);
            view.gap_before = true;
        }
        *cursor = Some(next);
        drop(state);
        self.changed();
    }
    pub fn observe_settled(&self, id: &str) {
        if let Some((view, _)) = self
            .mutable
            .lock()
            .expect("jobs model poisoned")
            .observed
            .get_mut(id)
        {
            view.streaming = false;
            self.changed();
        }
    }
    pub fn observe_failed(&self, id: &str, error: impl Into<String>) {
        let error = error.into();
        let mut state = self.mutable.lock().expect("jobs model poisoned");
        if let Some((view, _)) = state.observed.get_mut(id) {
            view.streaming = false;
            view.error = Some(error);
        } else {
            state.observed.insert(
                id.into(),
                (
                    ObservedJob {
                        job_id: id.into(),
                        text: String::new(),
                        gap_before: false,
                        streaming: false,
                        error: Some(error),
                    },
                    None,
                ),
            );
        }
        drop(state);
        self.changed();
    }
    pub fn observe_stopped(&self, id: &str) {
        if self
            .mutable
            .lock()
            .expect("jobs model poisoned")
            .observed
            .remove(id)
            .is_some()
        {
            self.changed();
        }
    }
}

/// Human kill passthrough; registry business state converges through streams.
pub async fn kill_job(
    registry: Arc<dyn JobRegistryFacade>,
    request: JobKillRequest,
) -> Result<JobKillValue, String> {
    registry.kill(&request.session_id, &request.job_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frame_budget_preserves_oversized_chunks() {
        let frames = output_frames(
            vec![
                JobChunk {
                    at: 0,
                    text: "abcd".into(),
                    channel: None,
                    gap_before: None,
                },
                JobChunk {
                    at: 4,
                    text: "ef".into(),
                    channel: None,
                    gap_before: None,
                },
            ],
            6,
            true,
            3,
        );
        assert_eq!(frames.len(), 2);
        assert!(matches!(
            frames[0],
            JobFollowFrame::Output {
                next: 4,
                lossy: Some(true),
                ..
            }
        ));
        assert!(matches!(
            frames[1],
            JobFollowFrame::Output {
                next: 6,
                lossy: None,
                ..
            }
        ));
    }
}
