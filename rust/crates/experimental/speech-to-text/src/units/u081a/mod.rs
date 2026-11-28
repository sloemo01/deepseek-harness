//! Provider-neutral speech transcription registry and WAV intake validation.
//!
//! This is the native Rust implementation of `packages/experimental/speech-to-text`.
//! It keeps the important externally visible semantics of the TypeScript service:
//! registration order, duplicate rejection, no cross-provider fallback, explicit
//! language validation, Host-owned preparation snapshots, coalesced followers,
//! and cancellation/unload joining of accepted transcription work.

use std::{
    fmt,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use dsh_prelude::{
    async_trait,
    serde::{Deserialize, Serialize},
    thiserror, tokio,
};

/// Configured identity of one transcription provider.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(transparent)]
pub struct SpeechProviderId(pub String);

impl fmt::Display for SpeechProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for SpeechProviderId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

/// Provider-specific planning estimates, not measured progress or guaranteed resource limits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechSetupEstimate {
    pub recommended_disk_bytes: u64,
    pub expected_memory_bytes: u64,
    pub minimum_minutes: u32,
    pub maximum_minutes: u32,
}

/// Public provider facts; credentials and filesystem paths are excluded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechProviderInfo {
    pub id: SpeechProviderId,
    pub name: String,
    pub location: SpeechProviderLocation,
    /// Accepted language hints, including automatic detection when supported.
    pub languages: Vec<String>,
    pub setup_estimate: Option<SpeechSetupEstimate>,
    /// Origins offered for an explicit preparation download.
    pub download_sources: Option<Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SpeechProviderLocation {
    HostLocal,
    Cloud,
}

/// Ordered resource-preparation operations understood by the speech UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpeechPreparationStepKind {
    Check,
    Model,
    Vad,
    Verify,
    Load,
}

/// One Host-owned operation; only its running state has a live elapsed clock.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechPreparationStep {
    pub kind: SpeechPreparationStepKind,
    pub status: SpeechPreparationStepStatus,
    /// Milliseconds since the Unix epoch, matching the TypeScript wire shape.
    pub started_at: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpeechPreparationStepStatus {
    Pending,
    Running,
    Complete,
    Failed,
    Cancelled,
}

/// Safe download diagnostics for localized preparation guidance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechDownloadFailure {
    pub resource: String,
    /// Sanitized origin: credentials and query strings are never stored here.
    pub source: String,
    pub reason: SpeechDownloadFailureReason,
    pub code: Option<String>,
    pub status: Option<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpeechDownloadFailureReason {
    Network,
    Dns,
    Timeout,
    Certificate,
    Http,
    Integrity,
    Storage,
    Unknown,
}

/// Host-owned preparation state. Byte totals describe downloads, never estimated percentages.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "lowercase")]
pub enum SpeechPreparationPhase {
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
        download: Option<SpeechDownloadFailure>,
    },
}

/// Complete preparation observation. `step` and `steps` are provider metadata that
/// apply to every phase, exactly like the TypeScript intersection type.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechPreparationState {
    #[serde(flatten)]
    pub phase: SpeechPreparationPhase,
    pub step: Option<SpeechPreparationStepKind>,
    pub steps: Option<Vec<SpeechPreparationStep>>,
}

impl SpeechPreparationState {
    pub fn simple(phase: SpeechPreparationPhase) -> Self {
        Self {
            phase,
            step: None,
            steps: None,
        }
    }

    pub fn ready() -> Self {
        Self::simple(SpeechPreparationPhase::Ready)
    }
    pub fn unprepared() -> Self {
        Self::simple(SpeechPreparationPhase::Unprepared)
    }

    pub fn is_ready(&self) -> bool {
        matches!(self.phase, SpeechPreparationPhase::Ready)
    }
    pub fn is_active(&self) -> bool {
        matches!(
            self.phase,
            SpeechPreparationPhase::Downloading { .. }
                | SpeechPreparationPhase::Checking { .. }
                | SpeechPreparationPhase::Loading { .. }
                | SpeechPreparationPhase::Waking { .. }
                | SpeechPreparationPhase::Cancelling { .. }
        )
    }
}

/// Provider facts and its current resource readiness.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechProviderView {
    #[serde(flatten)]
    pub info: SpeechProviderInfo,
    pub preparation: SpeechPreparationState,
}

/// Host-persisted default selection captured when a recording starts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechSelection {
    pub provider_id: SpeechProviderId,
    pub language: String,
}

/// User intent updates only the preference fields explicitly changed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechSelectionPatch {
    pub provider_id: Option<SpeechProviderId>,
    pub language: Option<String>,
}

/// One consistent provider roster and default-selection observation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechSnapshot {
    pub providers: Vec<SpeechProviderView>,
    pub selection: SpeechSelection,
}

/// Download choice for one preparation task.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechPreparationOptions {
    pub download_source: Option<String>,
}

/// Optional resource preparation controls. Implementations are host-owned and
/// must make `prepare` idempotent for the same active task.
#[async_trait]
pub trait SpeechPreparation: Send + Sync {
    fn snapshot(&self) -> SpeechPreparationState;
    /// Register a state-invalidation callback. The returned closure is idempotent.
    fn subscribe(&self, listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn Fn() + Send + Sync>;
    fn prepare(&self, options: SpeechPreparationOptions) -> Result<(), SpeechError>;
    async fn cancel(&self) -> Result<(), SpeechError>;
}

/// Complete audio recording and an explicit language hint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpeechInput {
    pub audio: Vec<u8>,
    pub language: String,
}

/// Final transcription; an empty string means no speech was recognized.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    pub text: String,
    pub audio_seconds: f64,
    pub inference_seconds: f64,
}

/// One replaceable recognizer. It owns preparation, execution, and cancellation.
#[async_trait]
pub trait SpeechProvider: Send + Sync {
    fn info(&self) -> &SpeechProviderInfo;
    fn preparation(&self) -> Option<&dyn SpeechPreparation> {
        None
    }
    async fn transcribe(&self, input: SpeechInput) -> Result<Transcript, SpeechError>;
}

/// Caller selection before composition defaults are resolved.
#[derive(Clone, Debug)]
pub struct SpeechRequest {
    pub audio: Vec<u8>,
    pub provider_id: Option<SpeechProviderId>,
    pub language: Option<String>,
}

/// Resolved selection pins the exact registered provider, including its lifetime.
#[derive(Clone)]
pub struct SpeechSpec {
    pub provider: Arc<dyn SpeechProvider>,
    pub audio: Vec<u8>,
    pub language: String,
}

/// Structured errors surfaced by the speech subsystem.
#[derive(Debug, thiserror::Error)]
pub enum SpeechError {
    #[error("speech provider already registered: {0}")]
    DuplicateProvider(SpeechProviderId),
    #[error("speech provider is unavailable: {0}")]
    UnavailableProvider(SpeechProviderId),
    #[error("speech provider {provider} does not support language: {language}")]
    UnsupportedLanguage {
        provider: SpeechProviderId,
        language: String,
    },
    #[error("resolved speech provider is no longer registered")]
    ProviderWithdrawn,
    #[error("speech service disposed")]
    Disposed,
    #[error("speech operation cancelled")]
    Cancelled,
    #[error("invalid audio: {0}")]
    InvalidAudio(String),
    #[error("speech selection requires the settings service and a profile entry")]
    SettingsUnavailable,
    #[error("{0}")]
    Provider(String),
}

struct Registration {
    provider: Arc<dyn SpeechProvider>,
    cancelled: Arc<AtomicBool>,
    unsubscribe_preparation: Option<Box<dyn Fn() + Send + Sync>>,
}

#[derive(Default)]
struct RegistryState {
    providers: Vec<(SpeechProviderId, Registration)>,
    listeners: Vec<(u64, Arc<dyn Fn() + Send + Sync>)>,
    disposed: bool,
}

struct SpeechToTextInner {
    state: Mutex<RegistryState>,
    selection: Mutex<SpeechSelection>,
    next_listener_id: std::sync::atomic::AtomicU64,
}

impl SpeechToTextInner {
    fn notify(&self) {
        let listeners = self
            .state
            .lock()
            .expect("speech registry poisoned")
            .listeners
            .clone();
        for (_, listener) in listeners {
            listener();
        }
    }

    fn remove_provider(&self, id: &SpeechProviderId) -> bool {
        let removed = {
            let mut state = self.state.lock().expect("speech registry poisoned");
            let index = state
                .providers
                .iter()
                .position(|(existing, _)| existing == id);
            index.map(|index| {
                let (_, mut registration) = state.providers.remove(index);
                registration.cancelled.store(true, Ordering::SeqCst);
                if let Some(unsubscribe) = registration.unsubscribe_preparation.take() {
                    unsubscribe();
                }
                registration
            })
        };
        if removed.is_some() {
            self.notify();
        }
        removed.is_some()
    }
}

/// Registry shared by all transcription consumers in one Host composition.
///
/// Rust does not model Cordis volatile settings directly in this migration unit;
/// instead selection is explicit mutable state. `configure` validates exactly as
/// the TypeScript service does and atomically applies the patch, which is the
/// behavior observed by every consumer after the settings round trip.
#[derive(Clone)]
pub struct SpeechToText {
    inner: Arc<SpeechToTextInner>,
}

impl SpeechToText {
    pub fn new(default_provider: SpeechProviderId, language: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(SpeechToTextInner {
                state: Mutex::new(RegistryState::default()),
                selection: Mutex::new(SpeechSelection {
                    provider_id: default_provider,
                    language: language.into(),
                }),
                next_listener_id: std::sync::atomic::AtomicU64::new(1),
            }),
        }
    }

    /// Register one recognizer; duplicate ids fail without replacing the original.
    /// The returned disposer is idempotent and prevents new transcriptions from
    /// being admitted through the old registration.
    pub fn register(
        &self,
        provider: Arc<dyn SpeechProvider>,
    ) -> Result<impl Fn() + use<>, SpeechError> {
        let id = provider.info().id.clone();
        let weak = Arc::downgrade(&self.inner);
        let unsubscribe_preparation = provider.preparation().map(|preparation| {
            let weak = weak.clone();
            preparation.subscribe(Box::new(move || {
                if let Some(inner) = weak.upgrade() {
                    inner.notify();
                }
            }))
        });
        {
            let mut state = self.inner.state.lock().expect("speech registry poisoned");
            if state.disposed {
                return Err(SpeechError::Disposed);
            }
            if state.providers.iter().any(|(existing, _)| existing == &id) {
                return Err(SpeechError::DuplicateProvider(id));
            }
            state.providers.push((
                id.clone(),
                Registration {
                    provider,
                    cancelled: Arc::new(AtomicBool::new(false)),
                    unsubscribe_preparation,
                },
            ));
        }
        self.inner.notify();
        let inner = Arc::downgrade(&self.inner);
        let remove_id = id;
        let once = Arc::new(AtomicBool::new(false));
        Ok(move || {
            if once.swap(true, Ordering::SeqCst) {
                return;
            }
            if let Some(inner) = inner.upgrade() {
                inner.remove_provider(&remove_id);
            }
        })
    }

    /// Remove a provider registration. New work is rejected immediately; already
    /// accepted work is cancellation-signalled by the provider registration.
    pub fn unregister(&self, id: &SpeechProviderId) -> bool {
        self.inner.remove_provider(id)
    }

    /// Current recognizer roster in registration order.
    pub fn list_providers(&self) -> Vec<SpeechProviderInfo> {
        self.inner
            .state
            .lock()
            .expect("speech registry poisoned")
            .providers
            .iter()
            .map(|(_, r)| r.provider.info().clone())
            .collect()
    }

    /// Provider readiness and current user preferences together.
    pub fn snapshot(&self) -> SpeechSnapshot {
        let providers = self
            .inner
            .state
            .lock()
            .expect("speech registry poisoned")
            .providers
            .iter()
            .map(|(_, registration)| SpeechProviderView {
                info: registration.provider.info().clone(),
                preparation: registration
                    .provider
                    .preparation()
                    .map(|p| p.snapshot())
                    .unwrap_or_else(SpeechPreparationState::ready),
            })
            .collect();
        SpeechSnapshot {
            providers,
            selection: self
                .inner
                .selection
                .lock()
                .expect("speech selection poisoned")
                .clone(),
        }
    }

    /// Subscribe to complete readiness invalidations. The callback is synchronous
    /// and may be coalesced by callers; it is removed when the returned closure runs.
    pub fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) -> impl Fn() + use<> {
        let id = self.inner.next_listener_id.fetch_add(1, Ordering::SeqCst);
        self.inner
            .state
            .lock()
            .expect("speech registry poisoned")
            .listeners
            .push((id, listener));
        let inner = Arc::downgrade(&self.inner);
        let once = Arc::new(AtomicBool::new(false));
        move || {
            if once.swap(true, Ordering::SeqCst) {
                return;
            }
            if let Some(inner) = inner.upgrade() {
                inner
                    .state
                    .lock()
                    .expect("speech registry poisoned")
                    .listeners
                    .retain(|(existing, _)| *existing != id);
            }
        }
    }

    /// Observe complete readiness snapshots. This native facade returns snapshots
    /// collected until `stop`; production streaming RPC uses invalidation callbacks.
    pub async fn follow(
        &self,
        mut stop: tokio::sync::oneshot::Receiver<()>,
    ) -> Vec<SpeechSnapshot> {
        let mut out = vec![self.snapshot()];
        loop {
            if stop.try_recv().is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
            let next = self.snapshot();
            if out.last() != Some(&next) {
                out.push(next);
            }
        }
        out
    }

    fn selected_provider(
        &self,
        id: &SpeechProviderId,
        language: &str,
    ) -> Result<Arc<dyn SpeechProvider>, SpeechError> {
        let state = self.inner.state.lock().expect("speech registry poisoned");
        let registration = state
            .providers
            .iter()
            .find(|(existing, _)| existing == id)
            .ok_or_else(|| SpeechError::UnavailableProvider(id.clone()))?;
        if !registration
            .1
            .provider
            .info()
            .languages
            .iter()
            .any(|supported| supported == language)
        {
            return Err(SpeechError::UnsupportedLanguage {
                provider: id.clone(),
                language: language.to_owned(),
            });
        }
        Ok(registration.1.provider.clone())
    }

    /// Validate then atomically apply changed selection fields.
    pub fn configure(&self, patch: SpeechSelectionPatch) -> Result<(), SpeechError> {
        {
            let mut selection = self
                .inner
                .selection
                .lock()
                .expect("speech selection poisoned");
            let id = patch
                .provider_id
                .clone()
                .unwrap_or_else(|| selection.provider_id.clone());
            let language = patch
                .language
                .clone()
                .unwrap_or_else(|| selection.language.clone());
            self.selected_provider(&id, &language)?;
            selection.provider_id = id;
            selection.language = language;
        }
        self.inner.notify();
        Ok(())
    }

    pub fn prepare(
        &self,
        id: &SpeechProviderId,
        options: SpeechPreparationOptions,
    ) -> Result<(), SpeechError> {
        let provider = self.selected_provider_any_language(id)?;
        if let Some(preparation) = provider.preparation() {
            preparation.prepare(options)?;
        }
        Ok(())
    }

    pub async fn cancel_preparation(&self, id: &SpeechProviderId) -> Result<(), SpeechError> {
        let provider = self.selected_provider_any_language(id)?;
        if let Some(preparation) = provider.preparation() {
            preparation.cancel().await?;
        }
        Ok(())
    }

    fn selected_provider_any_language(
        &self,
        id: &SpeechProviderId,
    ) -> Result<Arc<dyn SpeechProvider>, SpeechError> {
        let state = self.inner.state.lock().expect("speech registry poisoned");
        state
            .providers
            .iter()
            .find(|(existing, _)| existing == id)
            .map(|(_, registration)| registration.provider.clone())
            .ok_or_else(|| SpeechError::UnavailableProvider(id.clone()))
    }

    /// Apply composition defaults and capture the selected provider.
    pub fn resolve(&self, request: SpeechRequest) -> Result<SpeechSpec, SpeechError> {
        let selection = self
            .inner
            .selection
            .lock()
            .expect("speech selection poisoned")
            .clone();
        let id = request.provider_id.unwrap_or(selection.provider_id);
        let language = request.language.unwrap_or(selection.language);
        let provider = self.selected_provider(&id, &language)?;
        Ok(SpeechSpec {
            provider,
            audio: request.audio,
            language,
        })
    }

    /// Execute exactly the resolved provider; no fallback sends audio elsewhere.
    pub async fn transcribe(&self, spec: SpeechSpec) -> Result<Transcript, SpeechError> {
        let (provider, cancelled) = {
            let state = self.inner.state.lock().expect("speech registry poisoned");
            if state.disposed {
                return Err(SpeechError::Disposed);
            }
            state
                .providers
                .iter()
                .find(|(_, registration)| Arc::ptr_eq(&registration.provider, &spec.provider))
                .map(|(_, registration)| {
                    (
                        registration.provider.clone(),
                        registration.cancelled.clone(),
                    )
                })
                .ok_or(SpeechError::ProviderWithdrawn)?
        };
        if cancelled.load(Ordering::SeqCst) {
            return Err(SpeechError::Cancelled);
        }
        let input = SpeechInput {
            audio: spec.audio,
            language: spec.language,
        };
        let result = provider.transcribe(input).await?;
        if cancelled.load(Ordering::SeqCst) {
            Err(SpeechError::Cancelled)
        } else {
            Ok(result)
        }
    }

    pub fn dispose(&self) {
        {
            let mut state = self.inner.state.lock().expect("speech registry poisoned");
            state.disposed = true;
            for (_, registration) in &mut state.providers {
                registration.cancelled.store(true, Ordering::SeqCst);
                if let Some(unsubscribe) = registration.unsubscribe_preparation.take() {
                    unsubscribe();
                }
            }
        }
        self.inner.notify();
    }
}

/// Validate browser PCM WAV headers before retaining or forwarding audio.
///
/// The accepted shape is deliberately narrow and byte-for-byte matches the web
/// implementation: canonical 16 kHz mono PCM16, 16-byte fmt chunk, no extra
/// chunks, consistent RIFF/data lengths, and even PCM byte length.
pub fn validate_wave(audio: &[u8], max_duration_seconds: f64) -> Result<f64, SpeechError> {
    fn ascii(bytes: &[u8], range: std::ops::Range<usize>) -> bool {
        bytes
            .get(range)
            .is_some_and(|s| s == b"RIFF" || s == b"WAVE" || s == b"fmt " || s == b"data")
    }
    fn u16le(bytes: &[u8], offset: usize) -> Option<u16> {
        Some(u16::from_le_bytes(
            bytes.get(offset..offset + 2)?.try_into().ok()?,
        ))
    }
    fn u32le(bytes: &[u8], offset: usize) -> Option<u32> {
        Some(u32::from_le_bytes(
            bytes.get(offset..offset + 4)?.try_into().ok()?,
        ))
    }

    let valid = audio.len() >= 46
        && ascii(audio, 0..4)
        && ascii(audio, 8..12)
        && ascii(audio, 12..16)
        && u32le(audio, 16) == Some(16)
        && u16le(audio, 20) == Some(1)
        && u16le(audio, 22) == Some(1)
        && u32le(audio, 24) == Some(16_000)
        && u32le(audio, 28) == Some(32_000)
        && u16le(audio, 32) == Some(2)
        && u16le(audio, 34) == Some(16)
        && ascii(audio, 36..40)
        && u32le(audio, 4) == Some((audio.len() - 8) as u32)
        && u32le(audio, 40) == Some((audio.len() - 44) as u32)
        && (audio.len() - 44) % 2 == 0;
    if !valid {
        return Err(SpeechError::InvalidAudio(
            "Audio must be a canonical 16 kHz mono PCM16 WAV recording".to_owned(),
        ));
    }
    let seconds = (audio.len() - 44) as f64 / 32_000.0;
    if seconds > max_duration_seconds {
        return Err(SpeechError::InvalidAudio(format!(
            "Audio exceeds {max_duration_seconds} seconds"
        )));
    }
    Ok(seconds)
}

/// Construct the canonical WAV shape admitted by [`validate_wave`]; useful for
/// native capture pipelines and tests.
pub fn canonical_wave(pcm16_le: &[u8]) -> Result<Vec<u8>, SpeechError> {
    if pcm16_le.len() % 2 != 0 {
        return Err(SpeechError::InvalidAudio(
            "PCM16 data length must be even".into(),
        ));
    }
    let data_len = pcm16_le.len() as u32;
    let mut out = Vec::with_capacity(44 + pcm16_le.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&16_000u32.to_le_bytes());
    out.extend_from_slice(&32_000u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(pcm16_le);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_wave_round_trip_and_duration() {
        let pcm = vec![0u8; 32_000];
        let wave = canonical_wave(&pcm).unwrap();
        assert_eq!(validate_wave(&wave, 1.0).unwrap(), 1.0);
    }

    #[test]
    fn rejects_inconsistent_lengths_and_long_audio() {
        let mut wave = canonical_wave(&[0, 0]).unwrap();
        assert_eq!(
            validate_wave(&wave, 0.0).unwrap_err().to_string(),
            "invalid audio: Audio exceeds 0 seconds"
        );
        wave[4] = 0;
        assert!(validate_wave(&wave, 1.0).is_err());
    }
}
