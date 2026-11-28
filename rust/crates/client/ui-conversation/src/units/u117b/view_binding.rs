//! Platform-neutral draft view bindings and key/submission arbitration.
//!
//! DOM installation effects in the oracle become explicit state machines and
//! pure decision functions here. Native shell adapters wire these operations
//! to GPUI focus, scroll, file-picker, and keyboard events without changing
//! their externally visible behavior.

use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u117a::draft_editor::EditSelection;
use crate::units::u117a::input_machine::InputSubmitMode;

/// Busy-Enter delivery behavior accepted at settings and input boundaries.
pub type BusyEnterBehavior = InputSubmitMode;

/// Composer submit gesture (`enter` also represents the primary Send button).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ComposerSubmitGesture {
    Enter,
    Accelerated,
}

/// Resolve one submission gesture against the busy-Enter preference.
pub fn resolve_submit_mode(
    preferred: BusyEnterBehavior,
    running: bool,
    gesture: ComposerSubmitGesture,
    steering_available: bool,
) -> InputSubmitMode {
    if !running || !steering_available {
        return InputSubmitMode::Queue;
    }
    if gesture == ComposerSubmitGesture::Enter {
        return preferred;
    }
    match preferred {
        InputSubmitMode::Queue => InputSubmitMode::Steer,
        InputSubmitMode::Steer => InputSubmitMode::Queue,
    }
}

/// Live view values read by installed draft handlers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DraftViewGate {
    pub locked: bool,
    pub machine_busy: bool,
    pub can_steer_queue: bool,
    pub running: bool,
    pub steering_available: bool,
    pub busy_enter: InputSubmitMode,
    pub uploads_pending: bool,
    pub uploads_held_text: String,
    pub can_accept_drop: bool,
}

impl DraftViewGate {
    pub fn new() -> Self {
        Self {
            busy_enter: InputSubmitMode::Queue,
            ..Self::default()
        }
    }
}

/// Effects the shell must perform after keymap arbitration.
#[derive(Clone, Debug, PartialEq)]
pub enum DraftBindingEffect {
    Pass,
    PreventDefault,
    DismissPopup,
    RecallHistory,
    SteerQueue,
    ShowToast(String),
    Submit {
        mode: InputSubmitMode,
        source: &'static str,
    },
    Paste(String),
    IntakeFiles,
    Space,
}

/// Enter submission behavior exactly mirrors `installDraftKeymap`'s guard order.
pub fn submit_effect(gate: &DraftViewGate, accelerated: bool) -> DraftBindingEffect {
    if accelerated && gate.can_steer_queue {
        return DraftBindingEffect::SteerQueue;
    }
    if gate.uploads_pending {
        return DraftBindingEffect::ShowToast(gate.uploads_held_text.clone());
    }
    DraftBindingEffect::Submit {
        mode: resolve_submit_mode(
            gate.busy_enter,
            gate.running,
            if accelerated {
                ComposerSubmitGesture::Accelerated
            } else {
                ComposerSubmitGesture::Enter
            },
            gate.steering_available,
        ),
        source: "enter",
    }
}

pub fn can_submit(gate: &DraftViewGate) -> bool {
    !gate.locked && !gate.machine_busy
}

pub fn space_allowed(gate: &DraftViewGate) -> bool {
    !gate.machine_busy && !gate.locked
}

pub fn recall_history_allowed(gate: &DraftViewGate) -> bool {
    !gate.machine_busy && !gate.locked
}

pub fn paste_allowed(gate: &DraftViewGate) -> bool {
    !gate.machine_busy && !gate.locked
}

/// Geometry of the draft scrollport and selection rectangle in CSS pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DraftScrollGeometry {
    pub scroll_top: f32,
    pub scroll_height: f32,
    pub client_height: f32,
    pub viewport_top: f32,
    pub viewport_bottom: f32,
    pub selection_top: f32,
    pub selection_bottom: f32,
}

/// Compute the next scrollTop that reveals the DOM selection within the draft's
/// own scrollport. `None` means no scrolling is needed or possible.
pub fn reveal_selection_scroll_top(geometry: DraftScrollGeometry) -> Option<f32> {
    if geometry.scroll_height <= geometry.client_height {
        return None;
    }
    if geometry.selection_bottom > geometry.viewport_bottom {
        Some(geometry.scroll_top + geometry.selection_bottom - geometry.viewport_bottom)
    } else if geometry.selection_top < geometry.viewport_top {
        Some(geometry.scroll_top - (geometry.viewport_top - geometry.selection_top))
    } else {
        None
    }
}

/// Wheel forwarding at draft edges. Positive delta means downward wheel motion.
pub fn should_forward_draft_wheel(
    delta_y: f32,
    scroll_top: f32,
    client_height: f32,
    scroll_height: f32,
) -> bool {
    if delta_y == 0.0 {
        return false;
    }
    let at_top = scroll_top <= 0.0;
    let at_end = scroll_top + client_height >= scroll_height - 1.0;
    (delta_y < 0.0 && at_top) || (delta_y > 0.0 && at_end)
}

/// Convert a wheel delta mode to scrollport pixels.
pub fn draft_wheel_delta_y(
    delta_y: f32,
    delta_mode: WheelDeltaMode,
    line_height: Option<f32>,
    client_height: f32,
) -> f32 {
    match delta_mode {
        WheelDeltaMode::Pixel => delta_y,
        WheelDeltaMode::Line => delta_y * line_height.filter(|v| v.is_finite()).unwrap_or(16.0),
        WheelDeltaMode::Page => delta_y * client_height,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelDeltaMode {
    Pixel,
    Line,
    Page,
}

/// File picker availability mirrors `installDraftFilePicker`.
pub fn file_picker_available(
    gate: &DraftViewGate,
    input_mounted: bool,
    input_disabled: bool,
) -> bool {
    gate.can_accept_drop && input_mounted && !input_disabled
}

/// The toolbar press focus behavior is declarative in native UI: prevent the
/// press default and return focus to the draft when one is mounted.
pub fn keep_draft_focus(editor_mounted: bool) -> bool {
    editor_mounted
}

/// Mobile draft-submission keyboard dismissal is needed only when the draft
/// became empty and the editor still owns focus.
pub fn should_dismiss_mobile_keyboard(
    submitted_tag: bool,
    mobile: bool,
    editor_focused: bool,
    root_text_len: usize,
    destination_mounted: bool,
) -> bool {
    submitted_tag && mobile && editor_focused && root_text_len == 0 && destination_mounted
}

/// Selection helper used by shell adapters when no DOM selection exists.
pub fn collapsed_end_selection(end: usize) -> EditSelection {
    EditSelection { start: end, end }
}
