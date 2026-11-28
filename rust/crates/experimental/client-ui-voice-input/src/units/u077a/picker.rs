//! Reactive ownership rules for the microphone picker.
//!
//! The native shell performs device enumeration and capture acquisition; this
//! controller owns the exact ordering, stale-generation, visibility, selection,
//! interruption, and error-publication rules from `MicrophonePicker.tsx`.

use crate::units::u077a::{
    audio::{CaptureDeviceInfo, RecordingErrorKind},
    microphone::{
        MicrophoneChoice, MicrophoneDevice, reconcile_microphones, visible_microphone_choices,
    },
};

/// Effect the platform adapter must perform after a state transition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MicrophonePickerEffect {
    None,
    AcquirePreview { capture_id: u64 },
    ReleasePreview,
    RefreshDevices,
}

/// Observable picker state independent of the view toolkit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MicrophonePickerState {
    pub choices: Vec<MicrophoneChoice>,
    pub preview_capture: Option<u64>,
    pub error_kind: Option<RecordingErrorKind>,
    pub error_message: Option<String>,
}

/// Generation-tracked picker controller. Enumeration and capture ids are
/// monotonic within one mounted picker; older settlements are ignored exactly
/// like the browser closures.
#[derive(Clone, Debug, Default)]
pub struct MicrophonePickerController {
    pub state: MicrophonePickerState,
    enumeration_generation: u64,
    capture_generation: u64,
    awaiting_capture: Option<u64>,
    disposed: bool,
    hidden: bool,
}

impl MicrophonePickerController {
    pub fn new() -> Self {
        Self::default()
    }

    /// Construct the pre-enumeration rows exactly as the React state initializer:
    /// one selected row, with a blank label for the system input.
    pub fn with_selected(selected: &MicrophoneDevice) -> Self {
        let mut controller = Self::new();
        controller.state.choices = vec![MicrophoneChoice {
            id: selected.id.clone(),
            label: if selected.id.is_empty() {
                String::new()
            } else {
                selected.label.clone()
            },
            unavailable: false,
        }];
        controller
    }

    /// Selected-device identity changed. React remounts the effect for this
    /// dependency: reset the visible failure, release any old preview, and run
    /// a fresh enumeration even if no capture had been acquired yet. Multiple
    /// effects are returned in execution order because release and refresh are
    /// both required.
    pub fn selection_changed(&mut self) -> Vec<MicrophonePickerEffect> {
        if self.disposed {
            return Vec::new();
        }
        self.state.error_kind = None;
        self.state.error_message = None;
        let had_preview = self.state.preview_capture.is_some() || self.awaiting_capture.is_some();
        self.clear_preview();
        let mut effects = Vec::new();
        if had_preview {
            effects.push(MicrophonePickerEffect::ReleasePreview);
        }
        effects.push(MicrophonePickerEffect::RefreshDevices);
        effects
    }

    /// Start one enumeration pass. The returned id must be supplied to
    /// `enumeration_finished`/`enumeration_failed`.
    pub fn begin_enumeration(&mut self) -> u64 {
        self.enumeration_generation += 1;
        self.enumeration_generation
    }

    /// Apply the newest enumeration. Older success/failure settlement cannot
    /// erase a newer hot-plug result or start a stale capture.
    pub fn enumeration_finished(
        &mut self,
        enumeration_id: u64,
        inputs: &[crate::units::u077a::microphone::EnumeratedMicrophone],
        selected: &MicrophoneDevice,
        active_device: Option<&CaptureDeviceInfo>,
    ) -> MicrophonePickerEffect {
        if self.disposed || enumeration_id != self.enumeration_generation {
            return MicrophonePickerEffect::None;
        }
        let reconciled =
            reconcile_microphones(inputs, selected, active_device, &self.state.choices);
        self.state.choices = reconciled.choices;
        if reconciled.selected_missing {
            self.clear_preview();
            self.state.error_kind = None;
            self.state.error_message = None;
            return MicrophonePickerEffect::ReleasePreview;
        }
        if !self.hidden && self.state.preview_capture.is_none() && self.awaiting_capture.is_none() {
            self.capture_generation += 1;
            let capture_id = self.capture_generation;
            self.awaiting_capture = Some(capture_id);
            MicrophonePickerEffect::AcquirePreview { capture_id }
        } else {
            MicrophonePickerEffect::None
        }
    }

    /// Enumeration failure beside the field. Stale failures are suppressed.
    pub fn enumeration_failed(
        &mut self,
        enumeration_id: u64,
        kind: Option<RecordingErrorKind>,
        message: String,
    ) -> bool {
        if self.disposed || enumeration_id != self.enumeration_generation {
            return false;
        }
        self.state.error_kind = kind;
        self.state.error_message = Some(message);
        true
    }

    /// Permission grant/analyser setup completed for one capture.
    pub fn preview_acquired(&mut self, capture_id: u64) -> MicrophonePickerEffect {
        if self.disposed || self.awaiting_capture != Some(capture_id) {
            return MicrophonePickerEffect::None;
        }
        self.awaiting_capture = None;
        self.state.preview_capture = Some(capture_id);
        self.state.error_kind = None;
        self.state.error_message = None;
        MicrophonePickerEffect::RefreshDevices
    }

    /// Capture failed before or during publication. The choices remain usable;
    /// selecting another device creates a fresh mounted-effect generation in the
    /// adapter, so this error never blocks future selection.
    pub fn preview_failed(
        &mut self,
        capture_id: u64,
        kind: Option<RecordingErrorKind>,
        message: String,
    ) -> bool {
        if self.disposed || self.awaiting_capture != Some(capture_id) {
            return false;
        }
        self.awaiting_capture = None;
        self.state.preview_capture = None;
        self.state.error_kind = kind;
        self.state.error_message = Some(message);
        true
    }

    /// Device interruption while a preview is live. Publication is immediate
    /// even though platform resource release may still be asynchronous.
    pub fn preview_interrupted(&mut self, capture_id: u64) -> MicrophonePickerEffect {
        if self.disposed || self.state.preview_capture != Some(capture_id) {
            return MicrophonePickerEffect::None;
        }
        self.clear_preview();
        self.state.error_kind = Some(RecordingErrorKind::Interrupted);
        self.state.error_message = None;
        MicrophonePickerEffect::RefreshDevices
    }

    /// Hide the page: preview capture stops and no error is published. Showing
    /// the page starts a fresh enumeration/acquisition cycle.
    pub fn page_hidden(&mut self) -> MicrophonePickerEffect {
        self.hidden = true;
        let had_preview = self.state.preview_capture.is_some() || self.awaiting_capture.is_some();
        self.clear_preview();
        if had_preview {
            MicrophonePickerEffect::ReleasePreview
        } else {
            MicrophonePickerEffect::None
        }
    }
    pub fn page_visible(&mut self) -> MicrophonePickerEffect {
        self.hidden = false;
        if self.disposed {
            MicrophonePickerEffect::None
        } else {
            MicrophonePickerEffect::RefreshDevices
        }
    }

    /// Rows exposed by the select control.
    pub fn visible_choices(&self, selected_id: &str) -> Vec<MicrophoneChoice> {
        visible_microphone_choices(&self.state.choices, selected_id)
    }

    /// Whether the live input meter overlays the select control.
    pub fn meter_visible(&self, selected: &MicrophoneDevice) -> bool {
        self.state.preview_capture.is_some()
            && !self
                .visible_choices(&selected.id)
                .iter()
                .find(|device| device.id == selected.id)
                .is_some_and(|device| device.unavailable)
    }

    /// Unmount invalidates late grants, enumeration, failures and interruptions.
    pub fn dispose(&mut self) -> MicrophonePickerEffect {
        self.disposed = true;
        let had_capture = self.state.preview_capture.is_some() || self.awaiting_capture.is_some();
        self.clear_preview();
        if had_capture {
            MicrophonePickerEffect::ReleasePreview
        } else {
            MicrophonePickerEffect::None
        }
    }

    fn clear_preview(&mut self) {
        self.awaiting_capture = None;
        self.state.preview_capture = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u077a::microphone::EnumeratedMicrophone;

    fn input(id: &str, label: &str) -> EnumeratedMicrophone {
        EnumeratedMicrophone {
            device_id: id.into(),
            group_id: String::new(),
            label: label.into(),
        }
    }

    #[test]
    fn stale_enumeration_cannot_erase_newer_hotplug_state() {
        let mut controller = MicrophonePickerController::new();
        let first = controller.begin_enumeration();
        let second = controller.begin_enumeration();
        let selected = MicrophoneDevice {
            id: "usb".into(),
            label: "USB".into(),
        };
        controller.enumeration_finished(second, &[], &selected, None);
        assert!(
            controller
                .state
                .choices
                .iter()
                .any(|choice| choice.unavailable)
        );
        assert_eq!(
            controller.enumeration_finished(first, &[input("usb", "USB")], &selected, None),
            MicrophonePickerEffect::None
        );
        assert!(
            controller
                .state
                .choices
                .iter()
                .any(|choice| choice.unavailable)
        );
    }

    #[test]
    fn hidden_preview_recovers_only_after_visible_refresh() {
        let mut controller = MicrophonePickerController::new();
        let enumeration = controller.begin_enumeration();
        let selected = MicrophoneDevice::default();
        assert_eq!(
            controller.enumeration_finished(enumeration, &[input("usb", "USB")], &selected, None),
            MicrophonePickerEffect::AcquirePreview { capture_id: 1 }
        );
        assert_eq!(
            controller.preview_acquired(1),
            MicrophonePickerEffect::RefreshDevices
        );
        assert_eq!(
            controller.page_hidden(),
            MicrophonePickerEffect::ReleasePreview
        );
        assert_eq!(
            controller.page_visible(),
            MicrophonePickerEffect::RefreshDevices
        );
    }

    #[test]
    fn selection_change_releases_preview_clears_error_and_reenumerates() {
        let selected = MicrophoneDevice {
            id: "usb".into(),
            label: "USB microphone".into(),
        };
        let mut controller = MicrophonePickerController::with_selected(&selected);
        assert_eq!(controller.state.choices.len(), 1);
        assert_eq!(controller.state.choices[0].label, "USB microphone");
        controller.state.preview_capture = Some(7);
        controller.state.error_kind = Some(RecordingErrorKind::Permission);
        controller.state.error_message = Some("denied".into());
        assert_eq!(
            controller.selection_changed(),
            [
                MicrophonePickerEffect::ReleasePreview,
                MicrophonePickerEffect::RefreshDevices
            ]
        );
        assert_eq!(controller.state.preview_capture, None);
        assert_eq!(controller.state.error_kind, None);
        assert_eq!(controller.state.error_message, None);
    }

    #[test]
    fn unmount_ignores_late_permission_and_interruption() {
        let mut controller = MicrophonePickerController::new();
        let enumeration = controller.begin_enumeration();
        controller.enumeration_finished(
            enumeration,
            &[input("usb", "USB")],
            &MicrophoneDevice::default(),
            None,
        );
        assert_eq!(controller.dispose(), MicrophonePickerEffect::ReleasePreview);
        assert_eq!(controller.preview_acquired(1), MicrophonePickerEffect::None);
        assert_eq!(
            controller.preview_interrupted(1),
            MicrophonePickerEffect::None
        );
    }
}
