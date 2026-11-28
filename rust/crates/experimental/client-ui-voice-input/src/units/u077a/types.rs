//! Wire-exact speech recognition data consumed by the voice-input UI.

use std::fmt;

use dsh_prelude::serde::{Deserialize, Serialize};

/// Configured identity of one transcription provider.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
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
impl From<String> for SpeechProviderId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

/// Provider-specific planning estimates, not measured progress or guaranteed resource limits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechSetupEstimate {
    pub recommended_disk_bytes: u64,
    pub expected_memory_bytes: u64,
    pub minimum_minutes: u32,
    pub maximum_minutes: u32,
}

/// Whether recognition runs beside the Host or in a cloud service.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpeechProviderLocation {
    #[serde(rename = "host-local")]
    HostLocal,
    #[serde(rename = "cloud")]
    Cloud,
}

/// Ordered resource-preparation operations understood by the speech UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpeechPreparationStepKind {
    Check,
    Model,
    Vad,
    Verify,
    Load,
}

/// Host-owned preparation operation status.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpeechPreparationStepStatus {
    Pending,
    Running,
    Complete,
    Failed,
    Cancelled,
}

/// One Host-owned operation; only its running state has a live elapsed clock.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechPreparationStep {
    pub kind: SpeechPreparationStepKind,
    pub status: SpeechPreparationStepStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
}

/// Safe download diagnostics for localized preparation guidance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechDownloadFailure {
    pub resource: String,
    /// Sanitized origin: credentials and query strings are never stored here.
    pub source: String,
    pub reason: SpeechDownloadFailureReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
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

impl SpeechDownloadFailureReason {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Network => "network",
            Self::Dns => "dns",
            Self::Timeout => "timeout",
            Self::Certificate => "certificate",
            Self::Http => "http",
            Self::Integrity => "integrity",
            Self::Storage => "storage",
            Self::Unknown => "unknown",
        }
    }
}

/// Phase discriminator of the TypeScript preparation-state union.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpeechPreparationPhase {
    Unprepared,
    Ready,
    Standby,
    Cancelled,
    Downloading,
    Checking,
    Loading,
    Waking,
    Cancelling,
    Failed,
}

/// Host-owned preparation state. This struct preserves the TypeScript union's
/// intersection wire shape: `phase` is always present while union-member and
/// metadata fields appear only for the states that own them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechPreparationState {
    pub phase: SpeechPreparationPhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download: Option<SpeechDownloadFailure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<SpeechPreparationStepKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<Vec<SpeechPreparationStep>>,
}

impl Default for SpeechPreparationPhase {
    fn default() -> Self {
        Self::Unprepared
    }
}

impl SpeechPreparationState {
    pub fn simple(phase: SpeechPreparationPhase) -> Self {
        Self {
            phase,
            ..Self::default()
        }
    }
    pub fn downloading(
        resource: impl Into<String>,
        completed_bytes: u64,
        total_bytes: Option<u64>,
    ) -> Self {
        Self {
            phase: SpeechPreparationPhase::Downloading,
            resource: Some(resource.into()),
            completed_bytes: Some(completed_bytes),
            total_bytes,
            ..Self::default()
        }
    }
    pub fn timed(phase: SpeechPreparationPhase, started_at: u64) -> Self {
        debug_assert!(matches!(
            phase,
            SpeechPreparationPhase::Checking
                | SpeechPreparationPhase::Loading
                | SpeechPreparationPhase::Waking
                | SpeechPreparationPhase::Cancelling
        ));
        Self {
            phase,
            started_at: Some(started_at),
            ..Self::default()
        }
    }
    pub fn failed(message: impl Into<String>, download: Option<SpeechDownloadFailure>) -> Self {
        Self {
            phase: SpeechPreparationPhase::Failed,
            message: Some(message.into()),
            download,
            ..Self::default()
        }
    }
    pub fn with_steps(mut self, steps: Vec<SpeechPreparationStep>) -> Self {
        self.steps = Some(steps);
        self
    }
    pub fn with_step(mut self, step: SpeechPreparationStepKind) -> Self {
        self.step = Some(step);
        self
    }

    pub const fn is_ready_or_standby(&self) -> bool {
        matches!(
            self.phase,
            SpeechPreparationPhase::Ready | SpeechPreparationPhase::Standby
        )
    }
    pub const fn is_preparing(&self) -> bool {
        matches!(
            self.phase,
            SpeechPreparationPhase::Downloading
                | SpeechPreparationPhase::Checking
                | SpeechPreparationPhase::Loading
                | SpeechPreparationPhase::Waking
                | SpeechPreparationPhase::Cancelling
        )
    }
    pub const fn can_prepare(&self) -> bool {
        matches!(
            self.phase,
            SpeechPreparationPhase::Unprepared
                | SpeechPreparationPhase::Cancelled
                | SpeechPreparationPhase::Failed
        )
    }
    /// The operation currently worth disclosing: running first, then failed or cancelled.
    pub fn current_step(&self) -> Option<&SpeechPreparationStep> {
        self.steps.as_ref()?.iter().find(|step| {
            matches!(
                step.status,
                SpeechPreparationStepStatus::Running
                    | SpeechPreparationStepStatus::Failed
                    | SpeechPreparationStepStatus::Cancelled
            )
        })
    }
}

/// Public provider facts and its current resource readiness.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechProviderView {
    pub id: SpeechProviderId,
    pub name: String,
    pub location: SpeechProviderLocation,
    pub languages: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_estimate: Option<SpeechSetupEstimate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_sources: Option<Vec<String>>,
    pub preparation: SpeechPreparationState,
}

/// Host-persisted default selection captured when a recording starts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechSelection {
    pub provider_id: SpeechProviderId,
    pub language: String,
}

/// User intent updates only the preference fields explicitly changed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechSelectionPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<SpeechProviderId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

/// Download choice for one preparation task.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechPreparationOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_source: Option<String>,
}

/// One consistent provider roster plus audio intake limits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechCatalog {
    pub providers: Vec<SpeechProviderView>,
    pub selection: SpeechSelection,
    pub max_audio_bytes: usize,
    pub max_duration_seconds: f64,
}

impl SpeechCatalog {
    pub fn selected_provider(&self) -> Option<&SpeechProviderView> {
        self.providers
            .iter()
            .find(|provider| provider.id == self.selection.provider_id)
    }
}

/// Complete recording submitted for transcription, separate from Session admission.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptionRequest {
    pub audio_base64: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<SpeechProviderId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

/// Final transcription; an empty string means no speech was recognized.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Transcript {
    pub text: String,
    pub audio_seconds: f64,
    pub inference_seconds: f64,
}

/// Complete provider state, with a separate transport failure that never rewrites Host readiness.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SpeechReadiness {
    pub catalog: Option<SpeechCatalog>,
    pub connected: bool,
    pub error: Option<String>,
}

/// Caret/selection claim captured when recording starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenSpan {
    pub start: usize,
    pub end: usize,
    pub draft_rev: u64,
}

/// Result shape used by the generated Remote facade.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteResult<T, E> {
    Ok(T),
    Err(E),
}

impl<T, E> RemoteResult<T, E> {
    pub const fn is_ok(&self) -> bool {
        matches!(self, Self::Ok(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_uses_exact_camel_case_remote_wire_shape() {
        let catalog = SpeechCatalog {
            providers: vec![SpeechProviderView {
                id: SpeechProviderId::from("local"),
                name: "SenseVoiceSmall".into(),
                location: SpeechProviderLocation::HostLocal,
                languages: vec!["auto".into(), "zh".into()],
                setup_estimate: Some(SpeechSetupEstimate {
                    recommended_disk_bytes: 5_000_000_000,
                    expected_memory_bytes: 2_000_000_000,
                    minimum_minutes: 5,
                    maximum_minutes: 30,
                }),
                download_sources: Some(vec!["https://huggingface.co".into()]),
                preparation: SpeechPreparationState {
                    phase: SpeechPreparationPhase::Downloading,
                    resource: Some("model.onnx".into()),
                    completed_bytes: Some(10),
                    total_bytes: Some(20),
                    step: Some(SpeechPreparationStepKind::Model),
                    steps: Some(vec![SpeechPreparationStep {
                        kind: SpeechPreparationStepKind::Model,
                        status: SpeechPreparationStepStatus::Running,
                        started_at: Some(7),
                    }]),
                    ..SpeechPreparationState::default()
                },
            }],
            selection: SpeechSelection {
                provider_id: SpeechProviderId::from("local"),
                language: "auto".into(),
            },
            max_audio_bytes: 100,
            max_duration_seconds: 120.0,
        };
        let json = dsh_prelude::serde_json::to_value(&catalog).unwrap();
        assert_eq!(json["maxAudioBytes"], 100);
        assert_eq!(json["maxDurationSeconds"], 120.0);
        assert_eq!(json["selection"]["providerId"], "local");
        assert_eq!(
            json["providers"][0]["setupEstimate"]["recommendedDiskBytes"],
            5_000_000_000u64
        );
        assert_eq!(
            json["providers"][0]["downloadSources"][0],
            "https://huggingface.co"
        );
        assert_eq!(json["providers"][0]["preparation"]["phase"], "downloading");
        assert_eq!(json["providers"][0]["preparation"]["completedBytes"], 10);
        assert_eq!(json["providers"][0]["preparation"]["totalBytes"], 20);
        assert_eq!(
            json["providers"][0]["preparation"]["steps"][0]["startedAt"],
            7
        );
        assert!(json["providers"][0]["preparation"].get("message").is_none());
    }

    #[test]
    fn transcription_request_uses_remote_carrier_names() {
        let request = TranscriptionRequest {
            audio_base64: "AAAA".into(),
            provider_id: Some(SpeechProviderId::from("local")),
            language: Some("zh".into()),
        };
        assert_eq!(
            dsh_prelude::serde_json::to_value(request).unwrap(),
            dsh_prelude::serde_json::json!({
                "audioBase64": "AAAA",
                "providerId": "local",
                "language": "zh"
            })
        );
    }
}
