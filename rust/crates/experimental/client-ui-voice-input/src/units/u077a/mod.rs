//! Browser voice-input audio capture, preparation, waveform, and input-box state.

use dsh_prelude::serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoicePreparationPhase {
    Unprepared,
    Checking,
    Downloading,
    Loading,
    Ready,
    Standby,
    Failed,
    Cancelled,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum VoiceRecordingState {
    Idle,
    RequestingPermission,
    Recording,
    Transcribing,
    Failed,
}
#[derive(Clone, Debug, PartialEq)]
pub struct VoiceInputState {
    pub preparation: VoicePreparationPhase,
    pub recording: VoiceRecordingState,
    pub transcript: String,
    pub error: Option<String>,
    pub microphone_id: Option<String>,
    pub waveform: Vec<f32>,
}
impl Default for VoiceInputState {
    fn default() -> Self {
        Self {
            preparation: VoicePreparationPhase::Unprepared,
            recording: VoiceRecordingState::Idle,
            transcript: String::new(),
            error: None,
            microphone_id: None,
            waveform: Vec::new(),
        }
    }
}
impl VoiceInputState {
    pub fn begin_recording(&mut self) {
        self.recording = VoiceRecordingState::Recording;
        self.error = None;
        self.transcript.clear();
        self.waveform.clear()
    }
    pub fn finish_recording(&mut self) {
        if self.recording == VoiceRecordingState::Recording {
            self.recording = VoiceRecordingState::Transcribing
        }
    }
    pub fn transcription(&mut self, text: &str, insert: &str) {
        self.recording = VoiceRecordingState::Idle;
        self.transcript = insert_text(insert, text);
        self.waveform.clear()
    }
    pub fn fail(&mut self, error: String) {
        self.recording = VoiceRecordingState::Failed;
        self.error = Some(error)
    }
}

/// Insert dictated text at the caret without adding separators the user did not dictate.
pub fn insert_text(existing: &str, dictation: &str) -> String {
    format!("{existing}{dictation}")
}

/// Canonical speech audio is 16 kHz mono PCM16 WAV.
pub fn canonical_pcm_frame(sample: i16) -> f32 {
    sample as f32 / 32768.0
}
pub fn pcm16_to_f32(bytes: &[u8]) -> Result<Vec<f32>, String> {
    if bytes.len() % 2 != 0 {
        return Err("PCM16 audio length must be even".into());
    }
    Ok(bytes
        .chunks_exact(2)
        .map(|b| canonical_pcm_frame(i16::from_le_bytes([b[0], b[1]])))
        .collect())
}

/// Fixed waveform column reducer: peak absolute amplitude, clamped to [0,1].
pub fn waveform_peaks(samples: &[f32], columns: usize) -> Vec<f32> {
    if columns == 0 {
        return Vec::new();
    };
    let mut peaks = vec![0.0f32; columns];
    for (index, sample) in samples.iter().enumerate() {
        let column = index * columns / samples.len().max(1);
        peaks[column.min(columns - 1)] =
            peaks[column.min(columns - 1)].max(sample.abs().min(1.0f32))
    }
    peaks
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MicrophoneDevice {
    pub id: String,
    pub label: String,
    pub is_default: bool,
}
pub fn select_microphone(devices: &[MicrophoneDevice], preferred: Option<&str>) -> Option<String> {
    preferred
        .and_then(|id| devices.iter().find(|d| d.id == id))
        .map(|d| d.id.clone())
        .or_else(|| {
            devices
                .iter()
                .find(|d| d.is_default)
                .or(devices.first())
                .map(|d| d.id.clone())
        })
}

pub const VOICE_COPY_KEYS: &[&str] = &[
    "voiceInput",
    "voiceInput.setup",
    "voiceInput.prepare",
    "voiceInput.preparing",
    "voiceInput.ready",
    "voiceInput.retry",
    "voiceInput.cancel",
    "voiceInput.microphone",
    "voiceInput.defaultMicrophone",
    "voiceInput.permissionDenied",
    "voiceInput.transcriptionFailed",
];
