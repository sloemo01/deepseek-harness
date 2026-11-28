//! Plugin-owned voice-input lifecycle independent of the native shell adapter.

use std::collections::BTreeMap;

use crate::units::u077a::{
    audio::Recording,
    microphone::{MicrophoneDevice, MicrophoneDeviceStore},
    readiness::SpeechReadinessMirror,
    types::RemoteResult,
};

/// Dependencies named by the TypeScript plugin entry.
pub const INJECT: [&str; 3] = ["remote", "slots", "locale"];
/// Plugin-details bundle opened by voice setup navigation.
pub const VOICE_BUNDLE_KEY: &str = "@deepseek-ai/dsh-experimental-voice-input-bundle";

/// Unwrap the generated Remote carrier for configure/prepare/cancel calls.
/// Error identity is preserved rather than converted to UI text at this layer.
pub fn unwrap_remote_result<T, E>(result: RemoteResult<T, E>) -> Result<T, E> {
    match result {
        RemoteResult::Ok(value) => Ok(value),
        RemoteResult::Err(error) => Err(error),
    }
}

/// Lifecycle-owned microphone operations. Recordings are tracked until their
/// shared release settles, and plugin disposal joins every still-open capture.
#[derive(Debug, Default)]
pub struct VoiceInputLifecycle {
    microphone: MicrophoneDeviceStore,
    readiness: SpeechReadinessMirror,
    recordings: BTreeMap<u64, Recording>,
    next_recording: u64,
    disposed: bool,
}

impl VoiceInputLifecycle {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn microphone(&self) -> &MicrophoneDeviceStore {
        &self.microphone
    }
    pub fn microphone_mut(&mut self) -> &mut MicrophoneDeviceStore {
        &mut self.microphone
    }
    pub fn readiness(&self) -> &SpeechReadinessMirror {
        &self.readiness
    }
    pub fn readiness_mut(&mut self) -> &mut SpeechReadinessMirror {
        &mut self.readiness
    }
    pub fn select_microphone(&mut self, device: MicrophoneDevice) {
        self.microphone.set(device);
    }
    /// Create a capture bound to the current preference. An empty id follows
    /// the system input, exactly like omission of `deviceId.exact` in the browser.
    pub fn create_recording(&mut self) -> (u64, &mut Recording) {
        let id = self.next_recording;
        self.next_recording += 1;
        let device_id = self.microphone.snapshot().id.clone();
        self.recordings.insert(id, Recording::new(device_id));
        (
            id,
            self.recordings.get_mut(&id).expect("recording inserted"),
        )
    }
    pub fn recording(&mut self, id: u64) -> Option<&mut Recording> {
        self.recordings.get_mut(&id)
    }
    /// Remove one fully released capture. Removal is idempotent because the
    /// browser recording's disposal promise is shared and joined.
    pub fn release_recording(&mut self, id: u64) {
        if let Some(recording) = self.recordings.get_mut(&id) {
            recording.dispose();
        }
        self.recordings.remove(&id);
    }
    pub fn open_recording_count(&self) -> usize {
        self.recordings.len()
    }
    /// Withdraw UI and Remote together: every capture is released before the
    /// lifecycle is considered disposed. No replacement capture can be created.
    pub fn dispose(&mut self) {
        self.disposed = true;
        for recording in self.recordings.values_mut() {
            recording.dispose();
        }
        self.recordings.clear();
        self.readiness.dispose();
    }
    pub const fn disposed(&self) -> bool {
        self.disposed
    }
}

/// Host marker for the optional browser voice-input contribution. Native UI
/// behavior is supplied by the client-facing lifecycle in this unit.
pub fn apply() {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u077a::audio::RecordingErrorKind;

    #[test]
    fn recordings_follow_selection_and_plugin_disposal() {
        let mut lifecycle = VoiceInputLifecycle::new();
        lifecycle.select_microphone(MicrophoneDevice {
            id: "usb".into(),
            label: "USB microphone".into(),
        });
        let (id, recording) = lifecycle.create_recording();
        assert_eq!(recording.device_id(), "usb");
        recording.start().unwrap();
        assert_eq!(lifecycle.open_recording_count(), 1);
        lifecycle.dispose();
        assert_eq!(lifecycle.open_recording_count(), 0);
        assert!(lifecycle.disposed());
        let mut recording = Recording::new("usb");
        recording.dispose();
        assert_eq!(
            recording.start().unwrap_err().kind,
            RecordingErrorKind::Cancelled
        );
        let _ = id;
    }
}
