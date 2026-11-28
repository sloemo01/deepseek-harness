//! Canonical speech audio conversion, levels, waveform geometry, and capture ownership.

use std::{error::Error, fmt};

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u077a::locale::{VoiceLocale, translate};

/// Capture failure whose message is localized by the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RecordingErrorKind {
    Unavailable,
    Permission,
    Empty,
    Cancelled,
    Interrupted,
    DeviceMissing,
}

impl RecordingErrorKind {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::Permission => "permission",
            Self::Empty => "empty",
            Self::Cancelled => "cancelled",
            Self::Interrupted => "interrupted",
            Self::DeviceMissing => "deviceMissing",
        }
    }
}

/// Equivalent of the TypeScript `RecordingError`: its `message` is exactly the
/// stable kind string until a caller localizes it for presentation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordingError {
    pub kind: RecordingErrorKind,
}

impl RecordingError {
    pub const fn new(kind: RecordingErrorKind) -> Self {
        Self { kind }
    }
}
impl fmt::Display for RecordingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.kind.key())
    }
}
impl Error for RecordingError {}

/// Error value as it crosses the capture/Remote boundary. Browser `unknown`
/// failures become display strings at the adapter boundary; structured
/// `RecordingError` values keep their stable kind so localization does not
/// depend on English text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoiceFailure {
    Recording(RecordingErrorKind),
    Message(String),
}

impl From<RecordingError> for VoiceFailure {
    fn from(error: RecordingError) -> Self {
        Self::Recording(error.kind)
    }
}
impl From<String> for VoiceFailure {
    fn from(message: String) -> Self {
        Self::Message(message)
    }
}
impl From<&str> for VoiceFailure {
    fn from(message: &str) -> Self {
        Self::Message(message.to_owned())
    }
}

/// Exact `failureText` rendering for a boundary failure value.
pub fn localized_failure_text(failure: &VoiceFailure, locale: VoiceLocale) -> String {
    match failure {
        VoiceFailure::Recording(kind) => translate(locale, kind.key(), &[]),
        VoiceFailure::Message(message) => translate(locale, "failed", &[("message", message)]),
    }
}

/// Locale-owned failure rendering shared by previews and dictation. Platform
/// errors already carry their display message; recording failures instead use
/// their stable translation key.
pub fn failure_text(
    failure: &str,
    recording_kind: Option<RecordingErrorKind>,
    locale: VoiceLocale,
) -> String {
    match recording_kind {
        Some(kind) => localized_failure_text(&VoiceFailure::Recording(kind), locale),
        None => localized_failure_text(&VoiceFailure::Message(failure.to_owned()), locale),
    }
}

/// Encode mono floating-point samples as the canonical PCM16 WAV accepted by
/// the Host. Positive full scale is 32767 and negative full scale is -32768,
/// matching the browser implementation exactly.
pub fn encode_wave(samples: &[f32]) -> Vec<u8> {
    let mut bytes = vec![0u8; 44 + samples.len() * 2];
    let riff_size = bytes.len() as u32 - 8;
    bytes[0..4].copy_from_slice(b"RIFF");
    bytes[4..8].copy_from_slice(&riff_size.to_le_bytes());
    bytes[8..12].copy_from_slice(b"WAVE");
    bytes[12..16].copy_from_slice(b"fmt ");
    bytes[16..20].copy_from_slice(&16u32.to_le_bytes());
    bytes[20..22].copy_from_slice(&1u16.to_le_bytes());
    bytes[22..24].copy_from_slice(&1u16.to_le_bytes());
    bytes[24..28].copy_from_slice(&16_000u32.to_le_bytes());
    bytes[28..32].copy_from_slice(&32_000u32.to_le_bytes());
    bytes[32..34].copy_from_slice(&2u16.to_le_bytes());
    bytes[34..36].copy_from_slice(&16u16.to_le_bytes());
    bytes[36..40].copy_from_slice(b"data");
    bytes[40..44].copy_from_slice(&(samples.len() as u32 * 2).to_le_bytes());
    for (index, sample) in samples.iter().copied().enumerate() {
        let bounded = sample.clamp(-1.0, 1.0);
        let scale = if bounded < 0.0 { 32768.0 } else { 32767.0 };
        let value = (bounded * scale).round() as i16;
        bytes[44 + index * 2..46 + index * 2].copy_from_slice(&value.to_le_bytes());
    }
    bytes
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Encode binary recording bytes for the existing JSON Remote carrier: standard
/// padded base64 with no data-URL prefix. The browser chunks input only because
/// `String.fromCharCode(...bytes)` is variadic; chunking has no effect on output.
pub fn audio_base64(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let a = chunk[0] as u32;
        let b = chunk.get(1).copied().unwrap_or(0) as u32;
        let c = chunk.get(2).copied().unwrap_or(0) as u32;
        let value = (a << 16) | (b << 8) | c;
        output.push(BASE64[(value >> 18) as usize & 63] as char);
        output.push(BASE64[(value >> 12) as usize & 63] as char);
        output.push(if chunk.len() > 1 {
            BASE64[(value >> 6) as usize & 63] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            BASE64[value as usize & 63] as char
        } else {
            '='
        });
    }
    output
}

/// Canonical speech audio is 16 kHz mono PCM16 WAV.
pub fn canonical_pcm_frame(sample: i16) -> f32 {
    sample as f32 / 32768.0
}

/// Decode little-endian PCM16 bytes to canonical floating-point samples.
pub fn pcm16_to_f32(bytes: &[u8]) -> Result<Vec<f32>, String> {
    if bytes.len() % 2 != 0 {
        return Err("PCM16 audio length must be even".into());
    }
    Ok(bytes
        .chunks_exact(2)
        .map(|frame| canonical_pcm_frame(i16::from_le_bytes([frame[0], frame[1]])))
        .collect())
}

/// Root-mean-square level of one analyser frame, or zero without samples.
pub fn rms_amplitude(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32).sqrt()
}

/// Fixed waveform column reducer: peak absolute amplitude, clamped to `[0, 1]`.
pub fn waveform_peaks(samples: &[f32], columns: usize) -> Vec<f32> {
    if columns == 0 {
        return Vec::new();
    }
    let mut peaks = vec![0.0f32; columns];
    for (index, sample) in samples.iter().enumerate() {
        let column = (index * columns / samples.len().max(1)).min(columns - 1);
        peaks[column] = peaks[column].max(sample.abs().min(1.0));
    }
    peaks
}

/// The acquired input identity exposed by the native capture adapter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CaptureDeviceInfo {
    pub label: String,
    pub group_id: String,
}

/// Lifecycle of one microphone acquisition. Platform capture backends feed
/// already-native mono samples into this object; the object owns cancellation,
/// truncation, canonical WAV conversion, and idempotent release semantics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptureLifecycle {
    #[default]
    Idle,
    Previewing,
    Recording,
    Interrupted,
    Disposed,
}

/// One microphone acquisition equivalent to the browser `Recording` object.
/// The hardware/decoding boundary is deliberately narrow: native adapters push
/// 16 kHz mono samples and device metadata, while all externally visible
/// validation, waveform measurement, truncation and release rules live here.
#[derive(Debug)]
pub struct Recording {
    device_id: String,
    lifecycle: CaptureLifecycle,
    frames: Vec<f32>,
    level_window: Vec<f32>,
    device_info: Option<CaptureDeviceInfo>,
    interrupted_notification_sent: bool,
}

impl Recording {
    pub fn new(device_id: impl Into<String>) -> Self {
        Self {
            device_id: device_id.into(),
            lifecycle: CaptureLifecycle::Idle,
            frames: Vec::new(),
            level_window: Vec::with_capacity(256),
            device_info: None,
            interrupted_notification_sent: false,
        }
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }
    pub const fn lifecycle(&self) -> CaptureLifecycle {
        self.lifecycle
    }
    pub fn device_info(&self) -> Option<&CaptureDeviceInfo> {
        self.device_info.as_ref()
    }

    /// Enter preview after the platform grant resolves. A disposed object
    /// rejects late permission settlement exactly as the browser object does.
    pub fn preview(&mut self) -> Result<(), RecordingError> {
        if self.lifecycle == CaptureLifecycle::Disposed {
            return Err(RecordingError::new(RecordingErrorKind::Cancelled));
        }
        self.lifecycle = CaptureLifecycle::Previewing;
        Ok(())
    }

    /// Enter recording after the platform grant and recorder setup resolve.
    pub fn start(&mut self) -> Result<(), RecordingError> {
        if self.lifecycle == CaptureLifecycle::Disposed {
            return Err(RecordingError::new(RecordingErrorKind::Cancelled));
        }
        self.frames.clear();
        self.lifecycle = CaptureLifecycle::Recording;
        Ok(())
    }

    /// Publish metadata for the actually acquired input.
    pub fn set_device_info(&mut self, label: impl Into<String>, group_id: impl Into<String>) {
        self.device_info = Some(CaptureDeviceInfo {
            label: label.into(),
            group_id: group_id.into(),
        });
    }

    /// Feed one native mono frame batch. The most recent 256 samples form the
    /// analyser frame used by input meters and waveform rendering.
    pub fn push_samples(&mut self, samples: &[f32]) {
        if matches!(
            self.lifecycle,
            CaptureLifecycle::Disposed | CaptureLifecycle::Interrupted
        ) {
            return;
        }
        if self.lifecycle == CaptureLifecycle::Recording {
            self.frames.extend_from_slice(samples);
        }
        self.level_window.extend_from_slice(samples);
        if self.level_window.len() > 256 {
            let excess = self.level_window.len() - 256;
            self.level_window.drain(..excess);
        }
    }

    /// Measured RMS level, or zero outside capture.
    pub fn amplitude(&self) -> f32 {
        if matches!(
            self.lifecycle,
            CaptureLifecycle::Disposed | CaptureLifecycle::Interrupted
        ) {
            0.0
        } else {
            rms_amplitude(&self.level_window)
        }
    }

    /// Finish capture, truncate timer overshoot to the Host limit, and emit the
    /// canonical WAV. Empty or inactive capture is the stable `empty` failure.
    pub fn stop(&mut self, max_duration_seconds: f64) -> Result<Vec<u8>, RecordingError> {
        if self.lifecycle != CaptureLifecycle::Recording || self.frames.is_empty() {
            self.dispose();
            return Err(RecordingError::new(RecordingErrorKind::Empty));
        }
        let frames = ((max_duration_seconds.max(0.0) * 16_000.0).floor() as usize).max(1);
        let mut samples = self.frames.clone();
        samples.truncate(frames);
        self.dispose();
        Ok(encode_wave(&samples))
    }

    /// Mark a device interruption. The first notification is observable; repeat
    /// notifications are coalesced just like the browser object's disposal guard.
    pub fn interrupt(&mut self) -> Option<RecordingError> {
        if self.lifecycle == CaptureLifecycle::Disposed || self.interrupted_notification_sent {
            return None;
        }
        self.lifecycle = CaptureLifecycle::Interrupted;
        self.interrupted_notification_sent = true;
        self.frames.clear();
        self.level_window.clear();
        self.device_info = None;
        Some(RecordingError::new(RecordingErrorKind::Interrupted))
    }

    /// Release this recording and invalidate pending permission grants. Calling
    /// it repeatedly is intentionally harmless and joins the same logical release.
    pub fn dispose(&mut self) {
        self.lifecycle = CaptureLifecycle::Disposed;
        self.frames.clear();
        self.level_window.clear();
        self.device_info = None;
    }
}

/// Number of active input-meter bars for the browser formula
/// `ceil(clamp((20 log10(max(rms, .00001)) + 60) / 60) * bars)`.
pub fn input_level_active_bars(amplitude: f32, bars: usize) -> usize {
    if bars == 0 {
        return 0;
    }
    let decibels = 20.0f64 * f64::from(amplitude.max(0.00001)).log10();
    let fraction = ((decibels + 60.0) / 60.0).clamp(0.0, 1.0);
    (fraction * bars as f64).ceil() as usize
}

/// Geometry for one SVG waveform line in left-to-right DOM order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaveformBar {
    pub x: f32,
    pub y1: f32,
    pub y2: f32,
    pub opacity: f32,
}

/// Live 80-column microphone amplitude history. New samples enter at the
/// rightmost column and prior measurements shift left every 50 ms.
#[derive(Clone, Debug, PartialEq)]
pub struct WaveformModel {
    levels_right_to_left: [f32; 80],
    previous_ms: f64,
}

impl Default for WaveformModel {
    fn default() -> Self {
        Self {
            levels_right_to_left: [0.0; 80],
            previous_ms: f64::NEG_INFINITY,
        }
    }
}

impl WaveformModel {
    /// Clear all columns when a fresh recording mounts the waveform.
    pub fn reset(&mut self) {
        self.levels_right_to_left = [0.0; 80];
        self.previous_ms = f64::NEG_INFINITY;
    }

    /// Advance the animation clock. Calls inside the 50 ms throttle window are
    /// ignored without sampling a new level.
    pub fn advance(&mut self, now_ms: f64, amplitude: f32) -> bool {
        if now_ms - self.previous_ms < 50.0 {
            return false;
        }
        self.previous_ms = now_ms;
        let mut next = amplitude;
        for level in &mut self.levels_right_to_left {
            std::mem::swap(level, &mut next);
        }
        true
    }

    /// Exact SVG geometry for the 640×40 non-uniformly scaled viewbox.
    pub fn bars(&self) -> Vec<WaveformBar> {
        (0..80)
            .map(|left_index| {
                let level = self.levels_right_to_left[79 - left_index];
                let height = 1.0 + level.min(1.0 / 5.0).max(0.0) * 5.0 * 17.0;
                // The browser expression is `1 + min(1, level * 5) * 17`.
                let height = if level.is_sign_negative() {
                    1.0
                } else {
                    height
                };
                let x = left_index as f32 * 8.0 + 4.0;
                WaveformBar {
                    x,
                    y1: 20.0 - height,
                    y2: 20.0 + height,
                    opacity: 0.25 + left_index as f32 / 120.0,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_oracle_pcm_and_base64() {
        let bytes = encode_wave(&[-2.0, -0.5, 0.0, 0.5, 2.0]);
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 16000);
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 10);
        let values: Vec<i16> = (0..5)
            .map(|i| i16::from_le_bytes([bytes[44 + i * 2], bytes[45 + i * 2]]))
            .collect();
        assert_eq!(values, [-32768, -16384, 0, 16384, 32767]);
        assert_eq!(audio_base64(b"hello world"), "aGVsbG8gd29ybGQ=");
    }

    #[test]
    fn large_base64_is_standard() {
        let mut bytes = Vec::new();
        for index in 0..17_000u32 {
            bytes.push((index % 251) as u8);
        }
        let encoded = audio_base64(&bytes);
        assert_eq!(encoded.len(), 22668);
        assert!(
            encoded
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/' || c == '=')
        );
        let mut decoded = Vec::new();
        for chunk in encoded.as_bytes().chunks(4) {
            let values: Vec<u32> = chunk
                .iter()
                .map(|c| match c {
                    b'A'..=b'Z' => u32::from(c - b'A'),
                    b'a'..=b'z' => u32::from(c - b'a') + 26,
                    b'0'..=b'9' => u32::from(c - b'0') + 52,
                    b'+' => 62,
                    b'/' => 63,
                    _ => 0,
                })
                .collect();
            let value = (values[0] << 18) | (values[1] << 12) | (values[2] << 6) | values[3];
            decoded.push((value >> 16) as u8);
            if chunk[2] != b'=' {
                decoded.push((value >> 8) as u8);
            }
            if chunk[3] != b'=' {
                decoded.push(value as u8);
            }
        }
        assert_eq!(decoded, bytes);
    }

    #[test]
    fn input_meter_matches_browser_curve() {
        assert_eq!(input_level_active_bars(0.0, 8), 0);
        assert_eq!(input_level_active_bars(1.0, 8), 8);
        assert_eq!(input_level_active_bars(0.25, 8), 7);
    }

    #[test]
    fn waveform_shifts_newest_sample_at_right_and_throttles() {
        let mut waveform = WaveformModel::default();
        assert!(waveform.advance(0.0, 0.1));
        assert!(!waveform.advance(20.0, 1.0));
        assert!(waveform.advance(50.0, 0.0));
        let bars = waveform.bars();
        assert_eq!(bars[79].y2, 21.0);
        assert!(bars[78].y2 > 21.0);
        assert_eq!(bars[0].y2, 21.0);
    }

    #[test]
    fn recording_owns_canonical_truncation_and_empty_release() {
        let mut recording = Recording::new("usb");
        recording.start().unwrap();
        recording.push_samples(&[0.5; 32_001]);
        let wav = recording.stop(1.0).unwrap();
        assert_eq!(wav.len(), 44 + 32_000);
        assert_eq!(recording.lifecycle(), CaptureLifecycle::Disposed);
        assert_eq!(
            recording.stop(1.0).unwrap_err().kind,
            RecordingErrorKind::Empty
        );
    }
}
