//! Port of `render.ts`: the consuming-delta rendering, the `[status: …]`
//! line, and the public job projection the tool schemas expose.

use dsh_prelude::serde::{Deserialize, Serialize};

use super::{JobChannel, JobChunk, JobStatus, JobView};

/// Job state safe for model-authored programs; ownership and offsets are omitted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct PublicJobSnapshot {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub status: JobStatus,
    /// The live progress line while running, the terminal reason once settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub started_at: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<f64>,
}

/// The one-line qualifier the model reads beside a status: live progress
/// while the job runs, the terminal reason once it settled.
pub fn job_detail(progress: Option<&str>, detail: Option<&str>) -> Option<String> {
    progress
        .map(str::to_owned)
        .or_else(|| detail.map(str::to_owned))
}

/// Remove ownership, offsets, and limits from a registry projection.
pub fn public_job(job: &JobView) -> PublicJobSnapshot {
    let detail = job_detail(job.progress.as_deref(), job.detail.as_deref());
    PublicJobSnapshot {
        id: job.id.clone(),
        kind: job.kind.clone(),
        label: job.label.clone(),
        status: job.status,
        detail,
        started_at: job.started_at,
        finished_at: job.finished_at,
    }
}

/// Render generic status with optional detail as a bracketed status line.
pub fn status_line(status: JobStatus, detail: Option<&str>) -> String {
    match detail {
        Some(detail) => format!("[status: {}, {}]", status.as_str(), detail),
        None => format!("[status: {}]", status.as_str()),
    }
}

/// Status line of one public snapshot.
pub fn status_line_of(snapshot: &PublicJobSnapshot) -> String {
    status_line(snapshot.status, snapshot.detail.as_deref())
}

/// Render one consuming read for the model: stdout and unlabeled chunks in
/// order, then every stderr chunk in one `[stderr]` section, exactly as the
/// shell tools render a foreground result. `log` chunks are producer
/// narration for observers and never reach the model. Lost bytes end the
/// read with the shell tools' dropped-output notice, naming the spill files
/// the job's sources keep.
pub fn render_model_delta(chunks: &[JobChunk], lossy: bool, spill_paths: &[String]) -> String {
    let visible: Vec<&JobChunk> = chunks
        .iter()
        .filter(|chunk| chunk.channel != Some(JobChannel::Log))
        .collect();
    let out: String = visible
        .iter()
        .filter(|chunk| chunk.channel != Some(JobChannel::Stderr))
        .map(|chunk| chunk.text.as_str())
        .collect();
    let err: String = visible
        .iter()
        .filter(|chunk| chunk.channel == Some(JobChannel::Stderr))
        .map(|chunk| chunk.text.as_str())
        .collect();
    let separator = if !out.is_empty() && !out.ends_with('\n') {
        "\n"
    } else {
        ""
    };
    let body = if !err.is_empty() {
        format!("{out}{separator}[stderr]\n{err}")
    } else {
        out
    };
    if !lossy && !visible.iter().any(|chunk| chunk.gap_before) {
        return body;
    }
    let paths = if spill_paths.is_empty() {
        "(unavailable)".to_string()
    } else {
        spill_paths.join(", ")
    };
    let notice = format!("[some output was dropped from memory; full output: {paths}]");
    let separator = if !body.is_empty() && !body.ends_with('\n') {
        "\n"
    } else {
        ""
    };
    format!("{body}{separator}{notice}")
}
