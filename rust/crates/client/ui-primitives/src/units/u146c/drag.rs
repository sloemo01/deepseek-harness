//! Stable file preparation callbacks supplied by a transfer-owning plugin
//! (`file-drag-actions.ts`) and the draggable-image presentation contract
//! (`DraggableImage.tsx`).

use std::rc::Rc;

/// Caller-supplied export naming (mirrors `DragFileName` of `dsh-util-file-drag`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DragFileName {
    pub name: Option<String>,
    pub media_type: String,
    pub output_extension: Option<String>,
}

/// Content source: either in-memory bytes the application already holds
/// (`blob`) or a displayable URL the transfer owner fetches (`url`), plus the
/// optional Host-verifiable identity of its unmodified local original.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDragSource {
    pub name: Option<String>,
    pub media_type: String,
    pub output_extension: Option<String>,
    pub resource_address: Option<String>,
    pub content: FileDragContent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileDragContent {
    /// Browser `Blob`; natively the bytes the drag copies out.
    Blob(Vec<u8>),
    /// Browser `URL`; natively a fetchable displayable URL.
    Url(String),
}

impl FileDragSource {
    pub fn blob(name: DragFileName, bytes: Vec<u8>, resource_address: Option<String>) -> Self {
        Self {
            name: name.name,
            media_type: name.media_type,
            output_extension: name.output_extension,
            resource_address,
            content: FileDragContent::Blob(bytes),
        }
    }

    pub fn url(name: DragFileName, url: String, resource_address: Option<String>) -> Self {
        Self {
            name: name.name,
            media_type: name.media_type,
            output_extension: name.output_extension,
            resource_address,
            content: FileDragContent::Url(url),
        }
    }
}

/// Prepared operation; release cancels unused resources without ending an
/// active transfer.
pub trait PreparedFileDrag {
    /// Start the prepared transfer while the payload is writable.
    ///
    /// Returns true when the in-app (browser-equivalent) dragging proceeds;
    /// false when native dragging takes over.
    fn start(&mut self) -> bool;
    /// Release this preparation once the pointer leaves or the source unmounts.
    fn release(&mut self);
}

/// Presentation sees preparation and feedback; transport selection belongs to
/// the plugin.
pub trait FileDragActions {
    /// Prepare a transfer; the owner may cancel through `cancelled`.
    fn prepare(
        &self,
        source: FileDragSource,
        cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<Box<dyn PreparedFileDrag>>>>>;
    /// Display the plugin's localized retry message, independently of the
    /// originating component.
    fn report_failure(&self);
}

/// Shared handle type for components wired with file-drag actions.
pub type SharedFileDragActions = Rc<dyn FileDragActions>;

/// The drag lifecycle of `DraggableImage`/`useImageDrag`, compressed to the
/// decisions presentation owns: preparation starts on pointer press, cancels
/// when the pointer leaves before use, and exactly one click is suppressed
/// after a completed drag (`image-drag.ts` is owned by unit u131b; this is
/// the lane-local facade the image components compose).
#[derive(Debug, Default)]
pub struct ImageDragSession {
    preparing: bool,
    prepared: bool,
    dragged: bool,
    suppress_click: bool,
}

impl ImageDragSession {
    /// Pointer pressed on the image: begin preparation.
    pub fn begin(&mut self) {
        self.preparing = true;
    }

    /// Preparation settled successfully.
    pub fn prepared(&mut self) {
        self.preparing = false;
        self.prepared = true;
    }

    /// Preparation failed or was cancelled.
    pub fn preparation_failed(&mut self) {
        self.preparing = false;
    }

    /// Pointer left or source unmounted before any drag: release the
    /// preparation.
    pub fn cancel(&mut self) {
        self.preparing = false;
        self.prepared = false;
    }

    /// The drag gesture started with a ready preparation.
    pub fn drag_started(&mut self) -> bool {
        if !self.prepared {
            return false;
        }
        self.dragged = true;
        true
    }

    /// The drag ended; the mouse click following it is suppressed exactly once.
    pub fn drag_ended(&mut self) {
        if self.dragged {
            self.dragged = false;
            self.prepared = false;
            self.suppress_click = true;
        }
    }

    /// Consume the click-suppression latch; true suppresses this click.
    pub fn click(&mut self) -> bool {
        let suppress = self.suppress_click;
        self.suppress_click = false;
        suppress
    }

    pub fn is_preparing(&self) -> bool {
        self.preparing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_mouse_click_following_a_drag_is_suppressed() {
        let mut session = ImageDragSession::default();
        assert!(!session.click());
        session.begin();
        assert!(session.is_preparing());
        session.prepared();
        assert!(session.drag_started());
        session.drag_ended();
        assert!(session.click());
        assert!(!session.click());
    }

    #[test]
    fn cancellation_before_use_drops_the_preparation() {
        let mut session = ImageDragSession::default();
        session.begin();
        session.prepared();
        session.cancel();
        assert!(!session.drag_started());
        session.drag_ended();
        assert!(!session.click());
    }
}
