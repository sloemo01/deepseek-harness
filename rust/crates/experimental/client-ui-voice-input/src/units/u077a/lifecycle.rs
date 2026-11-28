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

/// UI slots populated by the browser contribution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceSlotComponent {
    VoiceInput,
    VoicePreparation,
    VoiceSetupPrompt,
}

/// Static registration facts shared by every native shell integration. The
/// first slot is unkeyed composer activity; both Plugins-page slots use the
/// voice bundle key and the `voice-input` locale namespace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceSlotRegistration {
    pub name: &'static str,
    pub key: Option<&'static str>,
    pub locale: &'static str,
    pub component: VoiceSlotComponent,
}

pub const VOICE_SLOT_REGISTRATIONS: [VoiceSlotRegistration; 3] = [
    VoiceSlotRegistration {
        name: "conversation.input.activity",
        key: None,
        locale: crate::units::u077a::locale::NS,
        component: VoiceSlotComponent::VoiceInput,
    },
    VoiceSlotRegistration {
        name: "plugins.bundle.config",
        key: Some(VOICE_BUNDLE_KEY),
        locale: crate::units::u077a::locale::NS,
        component: VoiceSlotComponent::VoicePreparation,
    },
    VoiceSlotRegistration {
        name: "plugins.bundle.activation",
        key: Some(VOICE_BUNDLE_KEY),
        locale: crate::units::u077a::locale::NS,
        component: VoiceSlotComponent::VoiceSetupPrompt,
    },
];

/// Presence mirror for the Plugins navigation service. Navigation is absent
/// rather than failing when the current Peer cannot use the Plugins page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PluginNavigationPresence(bool);
impl PluginNavigationPresence {
    pub const fn present(self) -> bool {
        self.0
    }
    pub fn enter(&mut self) {
        self.0 = true;
    }
    pub fn leave(&mut self) {
        self.0 = false;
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
    navigation: PluginNavigationPresence,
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
    pub fn navigation(&self) -> PluginNavigationPresence {
        self.navigation
    }
    pub fn navigation_enter(&mut self) {
        self.navigation.enter();
    }
    pub fn navigation_leave(&mut self) {
        self.navigation.leave();
    }
    /// Open the voice bundle details. Absent Plugins-page navigation is a no-op,
    /// matching the optional Cordis service lookup in the browser entry.
    pub fn open_settings(&self) -> Option<&'static str> {
        self.navigation.present().then_some(VOICE_BUNDLE_KEY)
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

/// Teardown work required by the browser `mountVoiceInput` transaction.
///
/// UI disposal always precedes Remote unmounting. `released_recordings` is the
/// number of still-open captures joined by UI disposal; the adapter uses it as
/// a diagnostic/ownership assertion, not as a retry signal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VoiceMountTeardown {
    pub dispose_ui: bool,
    pub unmount_remote: bool,
    pub released_recordings: usize,
}

/// Transaction state for `mountVoiceInput`.
///
/// The native shell adapter owns the asynchronous Remote mount and slot
/// registration calls. This transaction owns the exact commit/rollback shape:
/// the Remote must be mounted before UI registration; UI failure disposes the
/// partially registered UI and then unmounts the Remote; successful disposal
/// uses the same UI-then-Remote order and joins every open capture once.
#[derive(Debug, Default)]
pub struct VoiceMountTransaction {
    lifecycle: VoiceInputLifecycle,
    remote_mounted: bool,
    ui_registered: bool,
    finished: bool,
}

impl VoiceMountTransaction {
    pub fn new() -> Self {
        Self::default()
    }
    pub const fn remote_mounted(&self) -> bool {
        self.remote_mounted
    }
    pub const fn ui_registered(&self) -> bool {
        self.ui_registered
    }
    pub const fn finished(&self) -> bool {
        self.finished
    }
    pub fn lifecycle(&self) -> &VoiceInputLifecycle {
        &self.lifecycle
    }
    pub fn lifecycle_mut(&mut self) -> &mut VoiceInputLifecycle {
        &mut self.lifecycle
    }

    /// Commit successful `$mount(contribution)` settlement.
    pub fn commit_remote_mount(&mut self) -> bool {
        if self.finished || self.remote_mounted {
            return false;
        }
        self.remote_mounted = true;
        true
    }

    /// Commit successful registration of locale, readiness observation and all
    /// three slots. The static registration list is part of the mount contract.
    pub fn commit_ui_registration(&mut self) -> bool {
        if self.finished || !self.remote_mounted || self.ui_registered {
            return false;
        }
        self.ui_registered = true;
        true
    }

    /// Roll back after UI registration rejects. Even a partially registered UI
    /// fiber is disposed before the Remote contribution is unmounted.
    pub fn rollback_ui_registration(&mut self) -> VoiceMountTeardown {
        if self.finished || !self.remote_mounted || self.ui_registered {
            return VoiceMountTeardown::default();
        }
        self.finished = true;
        let released_recordings = self.lifecycle.open_recording_count();
        self.lifecycle.dispose();
        VoiceMountTeardown {
            dispose_ui: true,
            unmount_remote: true,
            released_recordings,
        }
    }

    /// Dispose a successfully mounted contribution. Late disposal is idempotent
    /// at the transaction boundary and returns no duplicate work.
    pub fn dispose(&mut self) -> VoiceMountTeardown {
        if self.finished || !self.ui_registered {
            return VoiceMountTeardown::default();
        }
        self.finished = true;
        let released_recordings = self.lifecycle.open_recording_count();
        self.lifecycle.dispose();
        VoiceMountTeardown {
            dispose_ui: true,
            unmount_remote: true,
            released_recordings,
        }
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

    #[test]
    fn mount_transaction_rolls_back_ui_failure_and_disposes_in_ui_then_remote_shape() {
        let mut failed = VoiceMountTransaction::new();
        assert_eq!(
            failed.rollback_ui_registration(),
            VoiceMountTeardown::default()
        );
        assert!(failed.commit_remote_mount());
        let rollback = failed.rollback_ui_registration();
        assert!(rollback.dispose_ui);
        assert!(rollback.unmount_remote);
        assert!(failed.finished());
        assert_eq!(failed.dispose(), VoiceMountTeardown::default());

        let mut mounted = VoiceMountTransaction::new();
        assert!(!mounted.commit_ui_registration());
        assert!(mounted.commit_remote_mount());
        mounted.lifecycle_mut().create_recording();
        assert!(mounted.commit_ui_registration());
        let teardown = mounted.dispose();
        assert_eq!(teardown.released_recordings, 1);
        assert!(teardown.dispose_ui);
        assert!(teardown.unmount_remote);
        assert!(mounted.lifecycle().disposed());
    }
}
