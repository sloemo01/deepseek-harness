//! Authenticated, cancellation-aware controller facade for the speech capability.
//!
//! The Rust Remote transport lives in the host integration layer; this unit owns
//! the exact request validation, canonical base64 rules, byte/duration limits,
//! provider-routing decisions, and wire-shaped errors of the TypeScript
//! `SpeechController`.

use std::sync::Arc;

use dsh_prelude::{
    serde::{Deserialize, Serialize},
    thiserror,
};

/// Complete recording submitted for transcription, separate from Session admission.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptionRequest {
    pub audio_base64: String,
    pub provider_id: Option<String>,
    pub language: Option<String>,
}

/// Current provider choices and audio intake limits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpeechCatalog<S> {
    #[serde(flatten)]
    pub snapshot: S,
    pub max_audio_bytes: usize,
    pub max_duration_seconds: f64,
}

/// JSON-safe remote error with the stable experimental speech codes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechRemoteError {
    pub code: SpeechRemoteErrorCode,
    pub message: String,
    pub details: SpeechRemoteErrorDetails,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpeechRemoteErrorCode {
    #[serde(rename = "speech/invalid-audio")]
    InvalidAudio,
    #[serde(rename = "speech/transcription-failed")]
    TranscriptionFailed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechRemoteErrorDetails {
    pub reason: String,
}

impl std::fmt::Display for SpeechRemoteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}
impl std::error::Error for SpeechRemoteError {}

impl SpeechRemoteErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidAudio => "speech/invalid-audio",
            Self::TranscriptionFailed => "speech/transcription-failed",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SpeechControllerError {
    #[error("operation cancelled")]
    Cancelled,
    #[error(transparent)]
    Remote(#[from] SpeechRemoteError),
}

/// Narrow provider capability consumed by the controller. It is intentionally
/// object-safe and independent of the concrete speech registry crate so the
/// Remote host can bridge either implementation without a circular dependency.
#[async_trait::async_trait]
pub trait SpeechBackend: Send + Sync {
    type Snapshot: Clone + serde::Serialize + Send + Sync;
    async fn snapshot(&self) -> Self::Snapshot;
    async fn configure(
        &self,
        provider_id: Option<String>,
        language: Option<String>,
    ) -> Result<(), String>;
    fn prepare(&self, provider_id: &str, download_source: Option<String>) -> Result<(), String>;
    async fn cancel_preparation(&self, provider_id: &str) -> Result<(), String>;
    /// Return final transcript text, audio seconds and inference seconds.
    async fn transcribe(
        &self,
        audio: Vec<u8>,
        provider_id: Option<String>,
        language: Option<String>,
    ) -> Result<(String, f64, f64), String>;
}

/// Limits applied before decoding or calling a provider.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpeechControllerConfig {
    pub max_audio_bytes: usize,
    pub max_duration_seconds: f64,
}

impl Default for SpeechControllerConfig {
    fn default() -> Self {
        Self {
            max_audio_bytes: 4 * 1024 * 1024,
            max_duration_seconds: 120.0,
        }
    }
}

/// Final transcript returned by the remote procedure.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ControllerTranscript {
    pub text: String,
    pub audio_seconds: f64,
    pub inference_seconds: f64,
}

/// Stateless controller logic. Transport authentication and disposal are host
/// concerns; every public method is cancellation checked at admission and before
/// error mapping just like the TypeScript implementation.
pub struct SpeechController<B> {
    backend: Arc<B>,
    config: SpeechControllerConfig,
}

impl<B: SpeechBackend> SpeechController<B> {
    pub fn new(backend: Arc<B>, config: SpeechControllerConfig) -> Self {
        // Mirror schemastery: at least the fixed canonical WAV prefix plus one sample.
        assert!(
            config.max_audio_bytes >= 46,
            "maxAudioBytes must be at least 46"
        );
        assert!(
            config.max_duration_seconds >= 1.0,
            "maxDurationSeconds must be at least 1"
        );
        Self { backend, config }
    }

    pub async fn catalog(&self) -> SpeechCatalog<B::Snapshot> {
        SpeechCatalog {
            snapshot: self.backend.snapshot().await,
            max_audio_bytes: self.config.max_audio_bytes,
            max_duration_seconds: self.config.max_duration_seconds,
        }
    }

    pub async fn configure(
        &self,
        provider_id: Option<String>,
        language: Option<String>,
    ) -> Result<(), String> {
        self.backend.configure(provider_id, language).await
    }

    pub fn prepare(
        &self,
        provider_id: &str,
        download_source: Option<String>,
    ) -> Result<(), String> {
        self.backend.prepare(provider_id, download_source)
    }

    pub async fn cancel_preparation(&self, provider_id: &str) -> Result<(), String> {
        self.backend.cancel_preparation(provider_id).await
    }

    /// Validate and transcribe one recording through the explicit provider selection.
    pub async fn transcribe(
        &self,
        request: TranscriptionRequest,
        cancelled: bool,
    ) -> Result<ControllerTranscript, SpeechControllerError> {
        if cancelled {
            return Err(SpeechControllerError::Cancelled);
        }
        if request.audio_base64.len() > self.config.max_audio_bytes.div_ceil(3) * 4 {
            return Err(invalid_audio("encoding-or-size"));
        }
        let audio = match decode_canonical_base64(&request.audio_base64) {
            Ok(audio) if audio.len() <= self.config.max_audio_bytes => audio,
            Ok(_) => {
                return Err(transcription_failed(
                    "Audio exceeds the configured byte limit",
                ));
            }
            Err(reason) => return Err(transcription_failed(&reason)),
        };
        if let Err(message) = validate_wave_header(&audio, self.config.max_duration_seconds) {
            return Err(transcription_failed(&message));
        }
        match self
            .backend
            .transcribe(audio, request.provider_id, request.language)
            .await
        {
            Ok((text, audio_seconds, inference_seconds)) => {
                if cancelled {
                    Err(SpeechControllerError::Cancelled)
                } else {
                    Ok(ControllerTranscript {
                        text,
                        audio_seconds,
                        inference_seconds,
                    })
                }
            }
            Err(reason) => {
                if cancelled {
                    Err(SpeechControllerError::Cancelled)
                } else {
                    Err(transcription_failed(&reason))
                }
            }
        }
    }
}

fn invalid_audio(reason: &str) -> SpeechControllerError {
    SpeechRemoteError {
        code: SpeechRemoteErrorCode::InvalidAudio,
        message: "Audio is invalid or exceeds the configured byte limit".into(),
        details: SpeechRemoteErrorDetails {
            reason: reason.into(),
        },
    }
    .into()
}

fn transcription_failed(reason: &str) -> SpeechControllerError {
    SpeechRemoteError {
        code: SpeechRemoteErrorCode::TranscriptionFailed,
        message: reason.into(),
        details: SpeechRemoteErrorDetails {
            reason: reason.into(),
        },
    }
    .into()
}

/// Decode strict canonical base64: no whitespace, correct padding, and re-encoding
/// must reproduce the input byte-for-byte.
pub fn decode_canonical_base64(encoded: &str) -> Result<Vec<u8>, String> {
    if encoded.len() % 4 != 0 {
        return Err("Audio must use canonical base64 encoding".into());
    }
    let mut out = Vec::with_capacity(encoded.len() / 4 * 3);
    let bytes = encoded.as_bytes();
    for (chunk_index, chunk) in bytes.chunks(4).enumerate() {
        let last = chunk_index == bytes.len() / 4 - 1;
        let pad = if last {
            chunk.iter().rev().take_while(|&&c| c == b'=').count()
        } else {
            0
        };
        if pad > 2 || chunk[..4 - pad].iter().any(|&c| c == b'=') {
            return Err("Audio must use canonical base64 encoding".into());
        }
        let mut acc = 0u32;
        let mut bits = 0u32;
        for &c in &chunk[..4 - pad] {
            let value = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return Err("Audio must use canonical base64 encoding".into()),
            } as u32;
            acc = (acc << 6) | value;
            bits += 6;
        }
        acc <<= 24 - bits;
        out.push((acc >> 16) as u8);
        if pad < 2 {
            out.push((acc >> 8) as u8);
        }
        if pad < 1 {
            out.push(acc as u8);
        }
    }
    if encode_base64(&out) != encoded {
        return Err("Audio must use canonical base64 encoding".into());
    }
    Ok(out)
}

pub fn encode_base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let a = chunk[0] as u32;
        let b = chunk.get(1).copied().unwrap_or(0) as u32;
        let c = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (a << 16) | (b << 8) | c;
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// Local copy of the canonical WAV contract, kept narrow so the controller can
/// enforce intake before any provider sees bytes.
pub fn validate_wave_header(audio: &[u8], max_duration_seconds: f64) -> Result<f64, String> {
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
    let canonical = audio.len() >= 46
        && audio.get(0..4) == Some(b"RIFF")
        && audio.get(8..12) == Some(b"WAVE")
        && audio.get(12..16) == Some(b"fmt ")
        && u32le(audio, 16) == Some(16)
        && u16le(audio, 20) == Some(1)
        && u16le(audio, 22) == Some(1)
        && u32le(audio, 24) == Some(16_000)
        && u32le(audio, 28) == Some(32_000)
        && u16le(audio, 32) == Some(2)
        && u16le(audio, 34) == Some(16)
        && audio.get(36..40) == Some(b"data")
        && u32le(audio, 4) == Some((audio.len() - 8) as u32)
        && u32le(audio, 40) == Some((audio.len() - 44) as u32)
        && (audio.len() - 44) % 2 == 0;
    if !canonical {
        return Err("Audio must be a canonical 16 kHz mono PCM16 WAV recording".into());
    }
    let seconds = (audio.len() - 44) as f64 / 32_000.0;
    if seconds > max_duration_seconds {
        return Err(format!("Audio exceeds {max_duration_seconds} seconds"));
    }
    Ok(seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_is_strictly_canonical() {
        assert_eq!(encode_base64(b"abc"), "YWJj");
        assert_eq!(decode_canonical_base64("YWJj").unwrap(), b"abc");
        assert!(decode_canonical_base64("YWJj\n").is_err());
        assert!(decode_canonical_base64("YQ==").unwrap() == b"a");
        assert!(decode_canonical_base64("YQ=").is_err());
    }
}
