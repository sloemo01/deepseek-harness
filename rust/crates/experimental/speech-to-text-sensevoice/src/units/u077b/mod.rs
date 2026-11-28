//! Managed local SenseVoice recognizer configuration, preparation state, input
//! validation, worker protocol, and inference orchestration contracts.

use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use dsh_prelude::{
    async_trait,
    serde::{Deserialize, Serialize},
    serde_json, thiserror,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SenseVoicePrecision {
    Int8,
    Fp32,
}

/// Local runtime, inference, and retention settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SenseVoiceConfig {
    pub provider_id: String,
    pub data_root: String,
    pub model_directory: Option<String>,
    pub vad_model_path: Option<String>,
    pub precision: SenseVoicePrecision,
    pub model_origin: Option<String>,
    pub model_origins: Vec<String>,
    pub model_probe_timeout_ms: u64,
    pub threads: u32,
    pub segment_seconds: f64,
    pub vad_threshold: f64,
    pub min_speech_seconds: f64,
    pub min_silence_seconds: f64,
    pub vad_onset_padding_seconds: f64,
    pub max_audio_bytes: usize,
    pub prepare_timeout_ms: u64,
    pub inference_timeout_ms: u64,
    pub idle_timeout_ms: u64,
    pub max_pending: u32,
    pub grace_ms: u64,
    pub max_log_bytes: usize,
    pub max_response_bytes: usize,
    pub progress_interval_ms: u64,
}

impl SenseVoiceConfig {
    pub fn new(data_root: impl Into<String>) -> Self {
        Self {
            provider_id: "sensevoice-local".into(),
            data_root: data_root.into(),
            model_directory: None,
            vad_model_path: None,
            precision: SenseVoicePrecision::Int8,
            model_origin: None,
            model_origins: vec![
                "https://huggingface.co".into(),
                "https://hf-mirror.com".into(),
            ],
            model_probe_timeout_ms: 3_000,
            threads: 2,
            segment_seconds: 30.0,
            vad_threshold: 0.5,
            min_speech_seconds: 0.25,
            min_silence_seconds: 0.5,
            vad_onset_padding_seconds: 0.3,
            max_audio_bytes: 4 * 1024 * 1024,
            prepare_timeout_ms: 3_600_000,
            inference_timeout_ms: 120_000,
            idle_timeout_ms: 300_000,
            max_pending: 4,
            grace_ms: 1_000,
            max_log_bytes: 64 * 1024,
            max_response_bytes: 128 * 1024,
            progress_interval_ms: 100,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.provider_id.is_empty() {
            return Err("providerId must not be empty".into());
        }
        if self.data_root.is_empty() {
            return Err("dataRoot is required".into());
        }
        for origin in self.model_origin.iter().chain(&self.model_origins) {
            validate_origin(origin)?;
        }
        if self.model_origins.is_empty() {
            return Err("modelOrigins must not be empty".into());
        }
        if self.threads == 0 {
            return Err("threads must be at least 1".into());
        }
        if !(1.0..=120.0).contains(&self.segment_seconds) {
            return Err("segmentSeconds must be between 1 and 120".into());
        }
        if !(0.0..=1.0).contains(&self.vad_threshold) {
            return Err("vadThreshold must be between 0 and 1".into());
        }
        if self.min_speech_seconds < 0.0 {
            return Err("minSpeechSeconds must be nonnegative".into());
        }
        if self.min_silence_seconds < 0.01 {
            return Err("minSilenceSeconds must be at least 0.01".into());
        }
        if !(0.0..=1.0).contains(&self.vad_onset_padding_seconds) {
            return Err("vadOnsetPaddingSeconds must be between 0 and 1".into());
        }
        if self.max_audio_bytes < 46 {
            return Err("maxAudioBytes must be at least 46".into());
        }
        if self.max_pending == 0 {
            return Err("maxPending must be at least 1".into());
        }
        for (name, value) in [
            ("modelProbeTimeoutMs", self.model_probe_timeout_ms),
            ("prepareTimeoutMs", self.prepare_timeout_ms),
            ("inferenceTimeoutMs", self.inference_timeout_ms),
            ("graceMs", self.grace_ms),
            ("progressIntervalMs", self.progress_interval_ms),
        ] {
            if value == 0 || value > i32::MAX as u64 {
                return Err(format!(
                    "{name} must be a positive integer no greater than 2147483647"
                ));
            }
        }
        if self.idle_timeout_ms > i32::MAX as u64 {
            return Err("idleTimeoutMs must be no greater than 2147483647".into());
        }
        if self.max_log_bytes == 0 || self.max_response_bytes == 0 {
            return Err("log and response byte limits must be positive".into());
        }
        Ok(())
    }

    /// Configured origins available for explicit downloads; offline deployments expose no choices.
    pub fn download_sources(&self) -> Vec<String> {
        if self.model_directory.is_some() && self.vad_model_path.is_some() {
            return Vec::new();
        }
        let origins: Box<dyn Iterator<Item = &String>> = match &self.model_origin {
            Some(origin) => Box::new(std::iter::once(origin)),
            None => Box::new(self.model_origins.iter()),
        };
        let mut set = BTreeSet::new();
        for origin in origins {
            set.insert(origin.trim_end_matches('/').to_owned());
        }
        set.into_iter().collect()
    }
}

fn validate_origin(origin: &str) -> Result<(), String> {
    let lower = origin.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://"))
        || origin.contains(['?', '#', '@'])
        || origin.chars().any(char::is_whitespace)
    {
        return Err("model origins must be HTTP(S) origins without credentials, query, fragment, or whitespace".into());
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DownloadFailureReason {
    Network,
    Dns,
    Timeout,
    Certificate,
    Http,
    Integrity,
    Storage,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SenseVoiceDownloadFailure {
    pub resource: String,
    pub source: String,
    pub reason: DownloadFailureReason,
    pub code: Option<String>,
    pub status: Option<u16>,
}

/// Inspect native error chains without publishing their messages.
pub fn classify_download_failure_chain(
    messages_and_codes: &[(Option<String>, Option<String>)],
) -> (DownloadFailureReason, Option<String>) {
    for (_, code) in messages_and_codes {
        let Some(code) = code else {
            continue;
        };
        let kind = match code.as_str() {
            "ENOTFOUND" | "EAI_AGAIN" => DownloadFailureReason::Dns,
            "ETIMEDOUT"
            | "ERR_SOCKET_CONNECTION_TIMEOUT"
            | "UND_ERR_CONNECT_TIMEOUT"
            | "UND_ERR_HEADERS_TIMEOUT"
            | "UND_ERR_BODY_TIMEOUT" => DownloadFailureReason::Timeout,
            c if c.starts_with("CERT_")
                || matches!(
                    c,
                    "ERR_TLS_CERT_ALTNAME_INVALID"
                        | "DEPTH_ZERO_SELF_SIGNED_CERT"
                        | "SELF_SIGNED_CERT_IN_CHAIN"
                        | "UNABLE_TO_VERIFY_LEAF_SIGNATURE"
                        | "UNABLE_TO_GET_ISSUER_CERT_LOCALLY"
                ) =>
            {
                DownloadFailureReason::Certificate
            }
            "ENOSPC" | "EDQUOT" | "EACCES" | "EPERM" | "EROFS" => DownloadFailureReason::Storage,
            "ECONNREFUSED" | "ECONNRESET" | "ENETUNREACH" | "EHOSTUNREACH" | "EPIPE"
            | "UND_ERR_SOCKET" => DownloadFailureReason::Network,
            _ => continue,
        };
        return (kind, Some(code.clone()));
    }
    if messages_and_codes
        .iter()
        .any(|(message, _)| message.as_deref() == Some("fetch failed"))
    {
        (DownloadFailureReason::Network, None)
    } else {
        (DownloadFailureReason::Unknown, None)
    }
}

#[derive(Debug, thiserror::Error)]
#[error("Unable to prepare speech resource: {download:?}")]
pub struct SpeechDownloadError {
    pub download: SenseVoiceDownloadFailure,
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct SpeechInputError(pub String);

/// Validate the canonical recording shape and decode PCM16 samples to normalized floats.
pub fn pcm16_samples_from_canonical_wave(
    audio: &[u8],
    max_audio_bytes: usize,
) -> Result<(Vec<f32>, f64), SpeechInputError> {
    if audio.len() > max_audio_bytes {
        return Err(SpeechInputError(
            "Audio exceeds the configured byte limit".into(),
        ));
    }
    if audio.len() < 46
        || &audio[0..4] != b"RIFF"
        || &audio[8..12] != b"WAVE"
        || &audio[12..16] != b"fmt "
        || &audio[36..40] != b"data"
    {
        return Err(SpeechInputError(
            "Audio must be a canonical 16 kHz mono PCM16 WAV recording".into(),
        ));
    }
    let u32le = |offset: usize| u32::from_le_bytes(audio[offset..offset + 4].try_into().unwrap());
    let u16le = |offset: usize| u16::from_le_bytes(audio[offset..offset + 2].try_into().unwrap());
    if u32le(16) != 16
        || u16le(20) != 1
        || u16le(22) != 1
        || u32le(24) != 16_000
        || u32le(28) != 32_000
        || u16le(32) != 2
        || u16le(34) != 16
        || u32le(4) as usize != audio.len() - 8
        || u32le(40) as usize != audio.len() - 44
        || (audio.len() - 44) % 2 != 0
    {
        return Err(SpeechInputError(
            "Audio must be a canonical 16 kHz mono PCM16 WAV recording".into(),
        ));
    }
    let pcm = &audio[44..];
    let samples = pcm
        .chunks_exact(2)
        .map(|bytes| i16::from_le_bytes([bytes[0], bytes[1]]) as f32 / 32768.0)
        .collect::<Vec<_>>();
    Ok((samples, (audio.len() - 44) as f64 / 32_000.0))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PreparationStepKind {
    Check,
    Model,
    Vad,
    Verify,
    Load,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PreparationStepStatus {
    Pending,
    Running,
    Complete,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreparationStep {
    pub kind: PreparationStepKind,
    pub status: PreparationStepStatus,
    pub started_at: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "lowercase")]
pub enum PreparationPhase {
    Unprepared,
    Ready,
    Standby,
    Cancelled,
    Downloading {
        resource: String,
        completed_bytes: u64,
        total_bytes: Option<u64>,
    },
    Checking {
        started_at: u64,
    },
    Loading {
        started_at: u64,
    },
    Waking {
        started_at: u64,
    },
    Cancelling {
        started_at: u64,
    },
    Failed {
        message: String,
        download: Option<SenseVoiceDownloadFailure>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SenseVoicePreparationState {
    #[serde(flatten)]
    pub phase: PreparationPhase,
    pub step: Option<PreparationStepKind>,
    pub steps: Vec<PreparationStep>,
}

/// Preparation publisher implementing step transitions and download-progress coalescing.
pub struct PreparationStateMachine {
    state: SenseVoicePreparationState,
    listeners: Vec<Box<dyn Fn() + Send + Sync>>,
    progress_interval: Duration,
    last_progress_at: Option<Instant>,
}

impl PreparationStateMachine {
    pub fn new(config: &SenseVoiceConfig) -> Self {
        let mut kinds = vec![PreparationStepKind::Check];
        if config.model_directory.is_none() {
            kinds.push(PreparationStepKind::Model);
        }
        if config.vad_model_path.is_none() {
            kinds.push(PreparationStepKind::Vad);
        }
        kinds.extend([PreparationStepKind::Verify, PreparationStepKind::Load]);
        Self {
            state: SenseVoicePreparationState {
                phase: PreparationPhase::Unprepared,
                step: None,
                steps: kinds
                    .into_iter()
                    .map(|kind| PreparationStep {
                        kind,
                        status: PreparationStepStatus::Pending,
                        started_at: None,
                    })
                    .collect(),
            },
            listeners: Vec::new(),
            progress_interval: Duration::from_millis(config.progress_interval_ms),
            last_progress_at: None,
        }
    }

    pub fn snapshot(&self) -> SenseVoicePreparationState {
        self.state.clone()
    }
    pub fn subscribe(&mut self, listener: Box<dyn Fn() + Send + Sync>) {
        self.listeners.push(listener);
    }

    /// Publish a new phase. Step transitions exactly follow the TypeScript owner:
    /// ready completes all steps; failure/cancel converts running work; a new step
    /// completes prior running work and starts the selected step once.
    pub fn publish(
        &mut self,
        phase: PreparationPhase,
        step: Option<PreparationStepKind>,
        now_ms: u64,
    ) {
        let mut steps = self.state.steps.clone();
        for item in &mut steps {
            if matches!(phase, PreparationPhase::Ready) {
                item.status = PreparationStepStatus::Complete;
            } else if step == Some(PreparationStepKind::Check)
                && item.kind != PreparationStepKind::Check
            {
                item.status = PreparationStepStatus::Pending;
            } else if step == Some(item.kind) {
                if item.status != PreparationStepStatus::Running {
                    item.status = PreparationStepStatus::Running;
                    item.started_at = Some(now_ms);
                }
            } else if item.status == PreparationStepStatus::Running {
                if matches!(phase, PreparationPhase::Standby) {
                    item.status = PreparationStepStatus::Cancelled;
                } else if matches!(phase, PreparationPhase::Failed { .. }) {
                    item.status = PreparationStepStatus::Failed;
                } else if matches!(phase, PreparationPhase::Cancelled) {
                    item.status = PreparationStepStatus::Cancelled;
                } else if step.is_some() {
                    item.status = PreparationStepStatus::Complete;
                }
            }
        }
        let downloading_same_resource = match (&self.state.phase, &phase) {
            (
                PreparationPhase::Downloading {
                    resource: a,
                    completed_bytes: old,
                    total_bytes: total,
                },
                PreparationPhase::Downloading {
                    resource: b,
                    completed_bytes: new,
                    ..
                },
            ) => {
                a == b
                    && Some(new) != total.as_ref().map(|_| new).filter(|_| false).or(Some(new))
                    && old != new
            }
            _ => false,
        };
        let coalesce = downloading_same_resource
            && self
                .last_progress_at
                .is_some_and(|at| at.elapsed() < self.progress_interval)
            && !matches!(&phase, PreparationPhase::Downloading { completed_bytes, total_bytes: Some(total), .. } if *completed_bytes == *total);
        self.state = SenseVoicePreparationState { phase, step, steps };
        if matches!(self.state.phase, PreparationPhase::Downloading { .. }) {
            self.last_progress_at = Some(Instant::now());
        }
        if !coalesce {
            for listener in &self.listeners {
                listener();
            }
        }
    }
}

/// Final transcript and measured durations.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SenseVoiceTranscript {
    pub text: String,
    pub audio_seconds: f64,
    pub inference_seconds: f64,
}

/// Narrow native inference facade; sherpa-onnx integration supplies the implementation.
#[async_trait]
pub trait SenseVoiceInferenceEngine: Send + Sync {
    async fn transcribe_segments(
        &self,
        samples: Vec<f32>,
        language: String,
    ) -> Result<String, String>;
}

/// Serial worker queue with bounded admission, cold-start measurement and idle reclamation contract.
pub struct SenseVoiceWorker<E> {
    engine: Arc<E>,
    config: SenseVoiceConfig,
    queue: tokio::sync::Mutex<()>,
    pending: Arc<Mutex<u32>>,
}

impl<E: SenseVoiceInferenceEngine> SenseVoiceWorker<E> {
    pub fn new(engine: Arc<E>, config: SenseVoiceConfig) -> Result<Self, String> {
        config.validate()?;
        Ok(Self {
            engine,
            config,
            queue: tokio::sync::Mutex::new(()),
            pending: Arc::new(Mutex::new(0)),
        })
    }

    /// Transcribe serially; admission above maxPending fails before queueing.
    pub async fn transcribe(
        &self,
        audio: &[u8],
        language: &str,
    ) -> Result<SenseVoiceTranscript, String> {
        {
            let mut pending = self.pending.lock().expect("speech worker pending poisoned");
            if *pending >= self.config.max_pending {
                return Err("SenseVoice worker has too many pending transcriptions".into());
            }
            *pending += 1;
        }
        let result = self.transcribe_admitted(audio, language).await;
        {
            let mut pending = self.pending.lock().expect("speech worker pending poisoned");
            *pending = pending.saturating_sub(1);
        }
        result
    }

    async fn transcribe_admitted(
        &self,
        audio: &[u8],
        language: &str,
    ) -> Result<SenseVoiceTranscript, String> {
        let (samples, audio_seconds) =
            pcm16_samples_from_canonical_wave(audio, self.config.max_audio_bytes)
                .map_err(|e| e.0)?;
        let _serial = self.queue.lock().await;
        let started = Instant::now();
        let engine = self.engine.clone();
        let language = language.to_owned();
        let work = engine.transcribe_segments(samples, language);
        let text = match tokio::time::timeout(
            Duration::from_millis(self.config.inference_timeout_ms),
            work,
        )
        .await
        {
            Ok(Ok(text)) => text,
            Ok(Err(error)) => return Err(error),
            Err(_) => {
                return Err(format!(
                    "SenseVoice inference timed out after {}ms",
                    self.config.inference_timeout_ms
                ));
            }
        };
        Ok(SenseVoiceTranscript {
            text: text.split_whitespace().collect::<Vec<_>>().join(" "),
            audio_seconds,
            inference_seconds: started.elapsed().as_secs_f64(),
        })
    }
}

/// Parse one bounded readiness frame: `{"port":1}` followed by newline.
pub fn parse_worker_ready_line(line: &str) -> Result<u16, String> {
    let value: serde_json::Value =
        serde_json::from_str(line).map_err(|_| "Invalid speech worker readiness".to_owned())?;
    let port = value
        .get("port")
        .and_then(serde_json::Value::as_u64)
        .ok_or_else(|| "Invalid speech worker readiness".to_owned())?;
    if (1..=65535).contains(&port) {
        Ok(port as u16)
    } else {
        Err("Invalid speech worker readiness".into())
    }
}

/// Decode a bounded worker response; marked input rejections become SpeechInputError.
pub fn parse_worker_transcript_response(
    status: u16,
    body: &[u8],
    limit: usize,
) -> Result<SenseVoiceTranscript, String> {
    if body.len() > limit {
        return Err("Speech transcript exceeded its byte limit".into());
    }
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| "Invalid speech worker response".to_owned())?;
    if !(200..300).contains(&status) {
        let message = value
            .get("error")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("Speech worker request failed");
        if (status == 400 || status == 413)
            && value.get("code").and_then(serde_json::Value::as_str) == Some("invalid-input")
        {
            return Err(format!("invalid-input: {message}"));
        }
        return Err(message.into());
    }
    let text = value
        .get("text")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "Invalid speech worker response".to_owned())?;
    let audio_seconds = value
        .get("audioSeconds")
        .and_then(serde_json::Value::as_f64)
        .filter(|v| *v >= 0.0)
        .ok_or_else(|| "Invalid speech worker response".to_owned())?;
    let inference_seconds = value
        .get("inferenceSeconds")
        .and_then(serde_json::Value::as_f64)
        .filter(|v| *v >= 0.0)
        .ok_or_else(|| "Invalid speech worker response".to_owned())?;
    Ok(SenseVoiceTranscript {
        text: text.into(),
        audio_seconds,
        inference_seconds,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn readiness_requires_valid_port() {
        assert_eq!(parse_worker_ready_line(r#"{"port":1234}"#).unwrap(), 1234);
        assert!(parse_worker_ready_line(r#"{"port":0}"#).is_err());
    }
}
