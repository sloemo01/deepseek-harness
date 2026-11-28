use std::collections::HashMap;
use std::fmt;

use dsh_prelude::serde::{Deserialize, Serialize};

/// Environment map corresponding to `NodeJS.ProcessEnv`.
pub type Environment = HashMap<String, String>;

/// Desktop update deployment environment.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum DesktopPublishPreset {
    Test,
    Production,
}

impl DesktopPublishPreset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Test => "test",
            Self::Production => "production",
        }
    }
}

impl fmt::Display for DesktopPublishPreset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Desktop update channel.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum DesktopUpdateChannel {
    Nightly,
    Stable,
}

impl DesktopUpdateChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Nightly => "nightly",
            Self::Stable => "stable",
        }
    }
}

impl fmt::Display for DesktopUpdateChannel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Supported desktop package target triples used by the publication pipeline.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
pub enum DesktopAutoUpdateTarget {
    #[serde(rename = "mac-arm64")]
    MacArm64,
    #[serde(rename = "mac-x64")]
    MacX64,
    #[serde(rename = "win-x64")]
    WinX64,
}

impl DesktopAutoUpdateTarget {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MacArm64 => "mac-arm64",
            Self::MacX64 => "mac-x64",
            Self::WinX64 => "win-x64",
        }
    }

    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "mac-arm64" => Some(Self::MacArm64),
            "mac-x64" => Some(Self::MacX64),
            "win-x64" => Some(Self::WinX64),
            _ => None,
        }
    }

    pub fn platform_arch(self) -> (&'static str, &'static str) {
        match self {
            Self::MacArm64 => ("darwin", "arm64"),
            Self::MacX64 => ("darwin", "x64"),
            Self::WinX64 => ("win32", "x64"),
        }
    }
}

impl fmt::Display for DesktopAutoUpdateTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Package signing/notarization qualification recorded at packaging time.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum DesktopPackageQualification {
    Signed,
    Notarized,
    Unsigned,
    Unnotarized,
}

impl DesktopPackageQualification {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Signed => "signed",
            Self::Notarized => "notarized",
            Self::Unsigned => "unsigned",
            Self::Unnotarized => "unnotarized",
        }
    }
}

/// One local file and its final object metadata.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct DesktopUploadArtifact {
    pub path: String,
    pub filename: String,
    pub key: String,
    #[serde(rename = "contentType")]
    pub content_type: String,
    #[serde(rename = "contentDisposition", skip_serializing_if = "Option::is_none")]
    pub content_disposition: Option<String>,
    #[serde(rename = "channelMetadata")]
    pub channel_metadata: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contents: Option<String>,
}

/// A validated installer or update upload, with channel metadata ordered last.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct DesktopUploadPlan {
    pub environment: DesktopPublishPreset,
    pub target: DesktopAutoUpdateTarget,
    pub version: String,
    #[serde(rename = "publicUrl")]
    pub public_url: String,
    pub bucket: String,
    #[serde(rename = "secretIdEnvName")]
    pub secret_id_env_name: String,
    #[serde(rename = "secretKeyEnvName")]
    pub secret_key_env_name: String,
    pub artifacts: Vec<DesktopUploadArtifact>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dirty: Option<bool>,
}

/// A publication operation targeting exactly one metadata object or installer.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct DesktopSingleUploadPlan {
    pub environment: DesktopPublishPreset,
    pub target: DesktopAutoUpdateTarget,
    pub version: String,
    #[serde(rename = "publicUrl")]
    pub public_url: String,
    pub bucket: String,
    #[serde(rename = "secretIdEnvName")]
    pub secret_id_env_name: String,
    #[serde(rename = "secretKeyEnvName")]
    pub secret_key_env_name: String,
    pub artifacts: [DesktopUploadArtifact; 1],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dirty: Option<bool>,
}

impl DesktopSingleUploadPlan {
    pub fn as_upload_plan(&self) -> DesktopUploadPlan {
        DesktopUploadPlan {
            environment: self.environment,
            target: self.target,
            version: self.version.clone(),
            public_url: self.public_url.clone(),
            bucket: self.bucket.clone(),
            secret_id_env_name: self.secret_id_env_name.clone(),
            secret_key_env_name: self.secret_key_env_name.clone(),
            artifacts: self.artifacts.to_vec(),
            commit: self.commit.clone(),
            dirty: self.dirty,
        }
    }
}

/// File identity computed from bytes, never inferred from object-store ETags.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct DesktopObjectDigest {
    pub size: u64,
    pub sha512: String,
}

/// Remote bytes, optional download filename header, and exact YAML for channel objects.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct DesktopRemoteObject {
    pub size: u64,
    pub sha512: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contents: Option<String>,
    #[serde(rename = "contentDisposition", skip_serializing_if = "Option::is_none")]
    pub content_disposition: Option<String>,
}

/// Credential-free, durably flushed publication event.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct DesktopPublishFailure {
    pub phase: String,
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    #[serde(rename = "requestId", skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(rename = "httpStatus", skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
}

/// Event type names are part of the durable JSONL journal format.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum DesktopPublishEventType {
    #[serde(rename = "object-present")]
    ObjectPresent,
    #[serde(rename = "put-intent")]
    PutIntent,
    #[serde(rename = "put-verified")]
    PutVerified,
    #[serde(rename = "feeds-complete")]
    FeedsComplete,
    #[serde(rename = "tag-pending")]
    TagPending,
    #[serde(rename = "complete")]
    Complete,
    #[serde(rename = "failed")]
    Failed,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct DesktopPublishEvent {
    #[serde(rename = "type")]
    pub event_type: DesktopPublishEventType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<DesktopPublishFailure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

impl DesktopPublishEvent {
    pub fn new(event_type: DesktopPublishEventType) -> Self {
        Self {
            event_type,
            failure: None,
            key: None,
            before: None,
            after: None,
        }
    }
}

/// Published files and feeds can succeed even when tag creation remains outstanding.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum DesktopPublishResult {
    Complete,
    PublishedTagPending {
        cause: dsh_prelude::serde_json::Value,
    },
}

/// A publication failure that requires reconciliation rather than a blind retry.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum DesktopPublishErrorCode {
    #[serde(rename = "conflict")]
    Conflict,
    #[serde(rename = "superseded")]
    Superseded,
    #[serde(rename = "invalid-plan")]
    InvalidPlan,
    #[serde(rename = "remote-changed")]
    RemoteChanged,
    #[serde(rename = "verification-failed")]
    VerificationFailed,
}

impl DesktopPublishErrorCode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Conflict => "conflict",
            Self::Superseded => "superseded",
            Self::InvalidPlan => "invalid-plan",
            Self::RemoteChanged => "remote-changed",
            Self::VerificationFailed => "verification-failed",
        }
    }
}

#[derive(Debug)]
pub struct DesktopPublishError {
    pub code: DesktopPublishErrorCode,
    pub message: String,
}

impl DesktopPublishError {
    pub fn new(code: DesktopPublishErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for DesktopPublishError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DesktopPublishError {}

/// Validated values handed to the privileged publisher.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct DesktopPublishRoute {
    #[serde(rename = "runId")]
    pub run_id: String,
    pub attempt: String,
    pub commit: String,
    #[serde(rename = "sourceRef")]
    pub source_ref: String,
    pub channel: DesktopUpdateChannel,
    #[serde(rename = "runnerName")]
    pub runner_name: String,
    #[serde(rename = "runnerLabel")]
    pub runner_label: String,
    pub target: DesktopAutoUpdateTarget,
    pub preset: DesktopPublishPreset,
}

/// Configured runner route.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct DesktopPublishRunnerRoute {
    pub label: String,
    pub target: Vec<DesktopAutoUpdateTarget>,
}

/// Public machine publication configuration; all secret fields are file references.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct DesktopPublishConfig {
    pub bucket: String,
    pub origin: String,
    #[serde(rename = "credentialsFile")]
    pub credentials_file: String,
    #[serde(rename = "edgeOneZoneId", skip_serializing_if = "Option::is_none")]
    pub edge_one_zone_id: Option<String>,
    #[serde(rename = "macOS", skip_serializing_if = "Option::is_none")]
    pub mac_os: Option<DesktopMacOsPublishConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub windows: Option<DesktopWindowsPublishConfig>,
    #[serde(rename = "githubApp", skip_serializing_if = "Option::is_none")]
    pub github_app: Option<DesktopGithubAppPublishConfig>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct DesktopMacOsPublishConfig {
    #[serde(rename = "signingIdentity")]
    pub signing_identity: String,
    #[serde(rename = "teamId")]
    pub team_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct DesktopWindowsPublishConfig {
    #[serde(rename = "certificateThumbprint")]
    pub certificate_thumbprint: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct DesktopGithubAppPublishConfig {
    #[serde(rename = "clientId")]
    pub client_id: String,
    #[serde(rename = "privateKeyFile")]
    pub private_key_file: String,
}

/// Explicit COS credential pair; contents never enter audit records.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct DesktopCosCredentials {
    #[serde(rename = "secretId")]
    pub secret_id: String,
    #[serde(rename = "secretKey")]
    pub secret_key: String,
}

/// Public, credential-free identity of one packaging attempt.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct DesktopRetainedSource {
    pub repository: String,
    #[serde(rename = "runId")]
    pub run_id: String,
    pub attempt: String,
    pub commit: String,
    #[serde(rename = "workflowCommit")]
    pub workflow_commit: String,
    #[serde(rename = "sourceRef")]
    pub source_ref: String,
    pub channel: DesktopUpdateChannel,
    #[serde(rename = "runnerName")]
    pub runner_name: String,
    pub target: DesktopAutoUpdateTarget,
    pub preset: DesktopPublishPreset,
    #[serde(rename = "productVersion")]
    pub product_version: String,
    pub version: String,
    #[serde(rename = "testReleaseId")]
    pub test_release_id: Option<String>,
    #[serde(rename = "publishRequested", skip_serializing_if = "Option::is_none")]
    pub publish_requested: Option<bool>,
    pub qualification: DesktopPackageQualification,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct DesktopRetainedFile {
    pub name: String,
    pub size: u64,
    pub sha512: String,
}

/// File inventory bound to the source packaging attempt.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct DesktopRetainedManifest {
    #[serde(rename = "schemaVersion")]
    pub schema_version: u32,
    pub source: DesktopRetainedSource,
    pub files: Vec<DesktopRetainedFile>,
}

/// Validated immutable update identity; no installer bytes are read.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct DesktopRolloutPlan {
    pub upload: DesktopSingleUploadPlan,
    pub expected: String,
}

/// Validated production destination and credentials; never serialize this value in diagnostics.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct DesktopPurgeConfig {
    #[serde(rename = "zoneId")]
    pub zone_id: String,
    #[serde(rename = "publicUrl")]
    pub public_url: String,
    #[serde(rename = "secretId")]
    pub secret_id: String,
    #[serde(rename = "secretKey")]
    pub secret_key: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DesktopPurgeStatus {
    Pending,
    Processing,
    Success,
    Failed,
    Timeout,
    Canceled,
    Unknown,
}

/// Non-secret evidence saved before submission and after every observation.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct DesktopPurgeRecord {
    #[serde(rename = "zoneId")]
    pub zone_id: String,
    #[serde(rename = "publicUrl")]
    pub public_url: String,
    #[serde(rename = "submittedAt")]
    pub submitted_at: String,
    #[serde(rename = "jobId", skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    pub status: DesktopPurgeStatus,
    #[serde(rename = "observedAt", skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DesktopPurgeRecoveryPolicy {
    pub interval_ms: u64,
    pub wait_ms: u64,
    pub allow_resubmit: bool,
}

/// A confirmed remote purge failure, distinct from an unconfirmed observation.
#[derive(Debug)]
pub struct DesktopPurgeExecutionError {
    pub status: DesktopPurgeStatus,
}

impl DesktopPurgeExecutionError {
    pub fn new(status: DesktopPurgeStatus) -> Self {
        Self { status }
    }
}

impl fmt::Display for DesktopPurgeExecutionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let status = match self.status {
            DesktopPurgeStatus::Failed => "failed",
            DesktopPurgeStatus::Timeout => "timeout",
            DesktopPurgeStatus::Canceled => "canceled",
            _ => "unknown",
        };
        write!(
            f,
            "website cache purge: {status}; inspect the task before manually rerunning"
        )
    }
}

impl std::error::Error for DesktopPurgeExecutionError {}

pub(crate) fn positive_id(value: &str) -> bool {
    !value.is_empty() && value.chars().all(|c| c.is_ascii_digit()) && !value.starts_with('0')
}

pub(crate) fn repository_name(value: &str) -> bool {
    let Some((owner, repo)) = value.split_once('/') else {
        return false;
    };
    !owner.is_empty()
        && !repo.is_empty()
        && owner
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
        && repo
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
}

pub(crate) fn sha512_base64_shape(value: &str) -> bool {
    value.len() == 88
        && value.ends_with("==")
        && value[..86]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/')
        && value.as_bytes()[86] == b'='
}
