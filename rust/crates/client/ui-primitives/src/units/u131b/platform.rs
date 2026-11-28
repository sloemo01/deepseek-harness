//! Platform-neutral interaction models and narrow host facades.

use std::time::Duration;

use dsh_ui_prelude::gpui::{App, ClipboardItem};

/// Values published by the web `data-input-modality` attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishedInputModality {
    Pointer,
    Keyboard,
}

impl PublishedInputModality {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pointer => "pointer",
            Self::Keyboard => "keyboard",
        }
    }
}

pub const INPUT_MODALITY_ATTRIBUTE: &str = "data-input-modality";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputPointerType {
    Mouse,
    Pen,
    Touch,
    Other,
}

/// Exact document-wide modality state machine from `input-modality.ts`.
/// Focus targets are opaque host ids; `0` is reserved for no target.
#[derive(Clone, Debug, Default)]
pub struct InputModalityModel {
    pointer_type: Option<InputPointerType>,
    pointer_owns_focus: bool,
    key_focus_origin: Option<u64>,
}

impl InputModalityModel {
    pub fn pointer_modality(&self) -> bool {
        self.pointer_type.is_some()
    }

    pub fn touch_modality(&self) -> bool {
        self.pointer_type == Some(InputPointerType::Touch)
    }

    pub fn published(&self) -> PublishedInputModality {
        if self.pointer_owns_focus {
            PublishedInputModality::Pointer
        } else {
            PublishedInputModality::Keyboard
        }
    }

    pub fn pointer_down(&mut self, pointer_type: InputPointerType) {
        self.pointer_type = Some(pointer_type);
        self.pointer_owns_focus = true;
        self.key_focus_origin = None;
    }

    /// Returns true when the published ring modality changed.
    pub fn key_down(&mut self, key: &str, composing: bool, origin: u64) -> bool {
        let before = self.published();
        self.pointer_type = None;
        if composing {
            self.key_focus_origin = None;
            return false;
        }
        self.key_focus_origin = (origin != 0).then_some(origin);
        if focus_navigation_key(key) {
            self.pointer_owns_focus = false;
        }
        self.published() != before
    }

    /// Focus movement after any key — not just navigation keys — returns the
    /// ring to keyboard when it targets a different control.
    pub fn focus_in(&mut self, target: u64) -> bool {
        if self.key_focus_origin.is_none_or(|origin| origin == target) {
            return false;
        }
        self.key_focus_origin = None;
        if !self.pointer_owns_focus {
            return false;
        }
        self.pointer_owns_focus = false;
        true
    }

    pub fn window_blur(&mut self) {
        self.key_focus_origin = None;
    }
}

fn focus_navigation_key(key: &str) -> bool {
    matches!(key, "Tab" | "Home" | "End" | "PageUp" | "PageDown")
        || key.starts_with("Arrow")
        || matches!(key, "tab" | "home" | "end" | "pageup" | "pagedown")
        || key.starts_with("arrow")
}

/// Grace before a pointer-dismissed popup closes.
pub const POINTER_GRACE: Duration = Duration::from_millis(200);
pub const POINTER_GRACE_MS: u64 = 200;

/// Cancelable delayed close. The host owns its timer; this model owns replacement
/// and cancellation semantics and is directly testable without a runtime.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PointerGraceModel {
    generation: u64,
    pending: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointerGraceDeadline {
    pub generation: u64,
    pub after: Duration,
}

impl PointerGraceModel {
    /// Schedule the close 200ms from now, replacing any pending one.
    pub fn arm(&mut self) -> PointerGraceDeadline {
        self.generation = self.generation.wrapping_add(1);
        self.pending = true;
        PointerGraceDeadline {
            generation: self.generation,
            after: POINTER_GRACE,
        }
    }

    /// Abort a pending close (the pointer came back).
    pub fn cancel(&mut self) {
        self.pending = false;
    }

    /// Returns whether the timer fire belongs to the latest armed close.
    pub fn finish(&mut self, generation: u64) -> bool {
        if self.pending && self.generation == generation {
            self.pending = false;
            true
        } else {
            false
        }
    }

    pub fn pending(&self) -> bool {
        self.pending
    }
}

/// Native clipboard write. GPUI's platform clipboard API is synchronous and does
/// not expose a denial result, so reaching the platform write is the acceptance
/// boundary. A browser/WASM adapter can implement [`ClipboardWriteFallback`] to
/// reproduce the oracle's execCommand fallback exactly.
pub trait ClipboardWriteFallback {
    fn write_text(&mut self, text: &str) -> bool;
}

pub fn write_clipboard(cx: &mut App, text: &str) -> bool {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
    true
}

pub fn write_clipboard_with_fallback(
    cx: &mut App,
    text: &str,
    fallback: Option<&mut dyn ClipboardWriteFallback>,
) -> bool {
    if write_clipboard(cx, text) {
        true
    } else if let Some(fallback) = fallback {
        fallback.write_text(text)
    } else {
        false
    }
}

/// File-drag source projection mirrored from `file-drag-actions.ts`. Ownership of
/// bytes and transfer preparation belongs to the file-drag lane; this unit keeps
/// gesture decisions independent of GPUI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileDragSource {
    Url {
        url: String,
        name: String,
        media_type: String,
        resource_address: Option<String>,
    },
    Blob {
        name: String,
        media_type: String,
        resource_address: Option<String>,
        len: usize,
    },
}

impl FileDragSource {
    pub fn for_image(
        src: &str,
        name: &str,
        original: Option<(usize, String)>,
        resource_address: Option<String>,
    ) -> Self {
        match original {
            Some((len, media_type)) => Self::Blob {
                name: name.to_string(),
                media_type,
                resource_address,
                len,
            },
            None => Self::Url {
                url: src.to_string(),
                name: name.to_string(),
                media_type: String::new(),
                resource_address,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImagePreparationState {
    #[default]
    Idle,
    Preparing,
    Ready,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageDragDecision {
    None,
    Prepare,
    Release,
    StartPrepared,
    NativeDragAllowed,
    CancelAndReportFailure,
    CancelAndRetry,
    SwallowClick,
}

/// Gesture controller for resource-backed images. It preserves the oracle's
/// distinction between speculative hover preparation (local resources do not
/// speculate on hover) and primary-press preparation.
#[derive(Clone, Debug)]
pub struct ImageDragModel {
    pub source: FileDragSource,
    pub state: ImagePreparationState,
    pub dragged: bool,
}

impl ImageDragModel {
    pub fn new(source: FileDragSource) -> Self {
        Self {
            source,
            state: ImagePreparationState::Idle,
            dragged: false,
        }
    }

    fn empty_source(&self) -> bool {
        matches!(&self.source, FileDragSource::Url { url, .. } if url.is_empty())
    }

    pub fn release(&mut self) -> ImageDragDecision {
        self.state = ImagePreparationState::Idle;
        ImageDragDecision::Release
    }

    /// Pointer enter or primary pointer down. Resource-backed originals prepare
    /// only on press; ordinary URL images also speculate on hover.
    pub fn intent(
        &mut self,
        primary_press: bool,
        draggable: bool,
        default_prevented: bool,
    ) -> ImageDragDecision {
        if default_prevented || !draggable || self.empty_source() {
            return ImageDragDecision::None;
        }
        let resource_backed = matches!(
            &self.source,
            FileDragSource::Url {
                resource_address: Some(_),
                ..
            } | FileDragSource::Blob {
                resource_address: Some(_),
                ..
            }
        );
        if resource_backed && !primary_press {
            return ImageDragDecision::None;
        }
        if self.state == ImagePreparationState::Idle {
            self.state = ImagePreparationState::Preparing;
            ImageDragDecision::Prepare
        } else {
            ImageDragDecision::None
        }
    }

    pub fn preparation_ready(&mut self) {
        if self.state == ImagePreparationState::Preparing {
            self.state = ImagePreparationState::Ready;
        }
    }

    pub fn preparation_failed(&mut self) {
        if self.state == ImagePreparationState::Preparing {
            self.state = ImagePreparationState::Failed;
        }
    }

    pub fn pointer_down(&mut self, primary: bool, draggable: bool) -> ImageDragDecision {
        self.dragged = false;
        if primary {
            self.intent(true, draggable, false)
        } else {
            ImageDragDecision::None
        }
    }

    pub fn pointer_leave(&mut self, buttons_primary: bool) -> ImageDragDecision {
        if !buttons_primary {
            self.release()
        } else {
            ImageDragDecision::None
        }
    }

    /// Drag start. Cross-origin ordinary HTTP images intentionally retain native
    /// dragging; every other unprepared local image cancels and retries/reports.
    pub fn drag_start(
        &mut self,
        same_origin_or_non_http: bool,
        default_prevented: bool,
    ) -> ImageDragDecision {
        if default_prevented || self.empty_source() {
            return ImageDragDecision::None;
        }
        self.dragged = true;
        match self.state {
            ImagePreparationState::Ready => ImageDragDecision::StartPrepared,
            ImagePreparationState::Failed => {
                self.state = ImagePreparationState::Idle;
                ImageDragDecision::CancelAndReportFailure
            }
            ImagePreparationState::Idle | ImagePreparationState::Preparing => {
                if matches!(self.source, FileDragSource::Url { .. }) && same_origin_or_non_http {
                    ImageDragDecision::NativeDragAllowed
                } else {
                    self.state = ImagePreparationState::Preparing;
                    ImageDragDecision::CancelAndRetry
                }
            }
        }
    }

    pub fn drag_end(&mut self) -> ImageDragDecision {
        self.release()
    }

    pub fn click_capture(&mut self, keyboard_click: bool) -> ImageDragDecision {
        if keyboard_click {
            self.dragged = false;
            return ImageDragDecision::None;
        }
        if self.dragged {
            self.dragged = false;
            ImageDragDecision::SwallowClick
        } else {
            ImageDragDecision::None
        }
    }
}

/// Whether a URL drag may use the browser/native default instead of file preparation.
pub fn ordinary_remote_drag_allowed(
    url_scheme: &str,
    cross_origin: bool,
    has_original: bool,
) -> bool {
    !has_original && matches!(url_scheme, "http" | "https") && cross_origin
}

/// DOM selectors whose cloned descendants become non-tabbable in a row drag image.
pub const ROW_DRAG_PREVIEW_DISABLE_SELECTOR: &str =
    "button, a[href], input, select, textarea, [tabindex], [contenteditable]";

#[derive(Clone, Debug, PartialEq)]
pub struct RowDragPreviewSpec {
    pub width: f32,
    pub height: f32,
    pub offset_x: f32,
    pub offset_y: f32,
    pub color: String,
    pub padding_inline_start: String,
    pub font: String,
    pub inherited_properties: Vec<(String, String)>,
}

/// Lifecycle state of the offscreen row snapshot. Native drag-image owners use
/// the spec and clear result; no DOM clone is exposed to business code.
#[derive(Clone, Debug, Default)]
pub struct RowDragPreviewModel {
    active: Option<RowDragPreviewSpec>,
    dragging: bool,
}

impl RowDragPreviewModel {
    pub fn start(&mut self, spec: RowDragPreviewSpec) {
        self.clear();
        self.dragging = true;
        self.active = Some(spec);
    }

    /// Cleanup reports whether this row started a drag, even if image creation failed.
    pub fn clear(&mut self) -> bool {
        let was_dragging = self.dragging;
        self.dragging = false;
        self.active = None;
        was_dragging
    }

    pub fn active(&self) -> Option<&RowDragPreviewSpec> {
        self.active.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modality_follows_navigation_and_keyed_focus_changes() {
        let mut model = InputModalityModel::default();
        model.pointer_down(InputPointerType::Mouse);
        assert!(model.pointer_modality());
        assert_eq!(model.published(), PublishedInputModality::Pointer);
        for key in ["Shift", "Escape", "a", "Control", "Meta", "Enter", " "] {
            model.key_down(key, false, 1);
            assert_eq!(model.published(), PublishedInputModality::Pointer, "{key}");
        }
        assert!(model.focus_in(2));
        assert_eq!(model.published(), PublishedInputModality::Keyboard);
        model.pointer_down(InputPointerType::Touch);
        assert!(model.touch_modality());
        model.key_down("ArrowDown", true, 1);
        assert_eq!(model.published(), PublishedInputModality::Pointer);
        assert!(!model.focus_in(2));
        model.key_down("Tab", false, 1);
        assert_eq!(model.published(), PublishedInputModality::Keyboard);
    }

    #[test]
    fn pointer_grace_replaces_and_cancels_pending_close() {
        let mut grace = PointerGraceModel::default();
        let first = grace.arm();
        assert_ne!(grace.arm(), first);
        grace.cancel();
        assert!(!grace.finish(first.generation));
        let latest = grace.arm();
        assert!(grace.finish(latest.generation));
        assert!(!grace.finish(latest.generation));
    }

    #[test]
    fn image_gestures_retry_failed_speculation_and_swallow_drag_click() {
        let mut image = ImageDragModel::new(FileDragSource::for_image(
            "https://example.test/a.png",
            "a.png",
            None,
            None,
        ));
        assert_eq!(image.intent(false, true, false), ImageDragDecision::Prepare);
        image.preparation_failed();
        assert_eq!(
            image.drag_start(false, false),
            ImageDragDecision::CancelAndReportFailure
        );
        assert_eq!(image.click_capture(false), ImageDragDecision::SwallowClick);
    }
}
