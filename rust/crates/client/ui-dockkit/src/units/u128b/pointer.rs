//! Pointer ownership shared by the docking surface and the float layer,
//! ported from `components/pointer.ts`.
//!
//! The TypeScript implementation hardens a gesture with DOM pointer capture
//! and then follows that one pointer on `window`. GPUI delivers the equivalent
//! window events to the view, so the native factoring is explicit: the view
//! forwards pointer events to [`GestureOwner`], while this module owns capture
//! bookkeeping, pointer-id filtering, supersede/end ordering, and reset
//! ordering. Those are the behavior-bearing rules the React hook pinned.

use std::cell::RefCell;
use std::rc::Rc;

/// Native pointer identity; GPUI uses integer pointer ids for mouse, pen, and touch.
pub type PointerId = i64;

/// The pointer facts a gesture reads. Coordinates are viewport pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PointerEventData {
    /// Pointer producing the event.
    pub pointer_id: PointerId,
    /// Viewport x.
    pub client_x: f64,
    /// Viewport y.
    pub client_y: f64,
    /// Primary button number for button events, when known.
    pub button: Option<i32>,
    /// Bitset of pressed buttons, when known.
    pub buttons: Option<u32>,
}

impl PointerEventData {
    /// Construct mouse-like event data at a point.
    pub fn at(pointer_id: PointerId, client_x: f64, client_y: f64) -> Self {
        Self {
            pointer_id,
            client_x,
            client_y,
            button: None,
            buttons: None,
        }
    }
}

/// Capture and owner-marker facade supplied by the render target.
///
/// Capture is hardening, not the mechanism: window events carry the gesture
/// either way. A target whose platform cannot capture simply implements
/// `capture_pointer` as a no-op, matching environments without DOM capture.
pub trait PointerCaptureTarget {
    /// Capture the pointer for the rest of the gesture when supported.
    fn capture_pointer(&mut self, pointer_id: PointerId);
    /// The pointer marker currently written on the target.
    fn dockkit_pointer(&self) -> Option<PointerId>;
    /// Write or clear the target's pointer marker.
    fn set_dockkit_pointer(&mut self, pointer_id: Option<PointerId>);
}

/// Shared capture target retained for one gesture.
pub type SharedCaptureTarget = Rc<RefCell<dyn PointerCaptureTarget>>;

/// Take ownership of the pointer for the rest of the gesture.
pub fn capture_pointer(target: &mut dyn PointerCaptureTarget, pointer_id: PointerId) {
    target.capture_pointer(pointer_id);
}

fn claim_target(target: &SharedCaptureTarget, pointer_id: PointerId) {
    let mut target = target.borrow_mut();
    target.capture_pointer(pointer_id);
    target.set_dockkit_pointer(Some(pointer_id));
}

fn release_target_marker(target: &SharedCaptureTarget, pointer_id: PointerId) {
    let mut target = target.borrow_mut();
    if target.dockkit_pointer() == Some(pointer_id) {
        target.set_dockkit_pointer(None);
    }
}

/// The three window followers one gesture installs in the TypeScript layer.
/// Native callers normally use [`GestureOwner`]; this shape remains useful to
/// adapters that already own their event subscription.
pub struct PointerFollowers {
    /// Pointer movement.
    pub on_move: Rc<dyn Fn(&PointerEventData)>,
    /// Release of the owning pointer.
    pub on_up: Rc<dyn Fn(&PointerEventData)>,
    /// Cancellation of the owning pointer.
    pub on_cancel: Rc<dyn Fn()>,
}

/// What one gesture does while it lasts and when it settles.
#[derive(Clone)]
pub struct GestureFollowers {
    /// Pointer movement.
    pub on_move: Rc<dyn Fn(&PointerEventData)>,
    /// The release. The gesture has already ended, and its preview reset,
    /// when this runs.
    pub on_up: Rc<dyn Fn(&PointerEventData)>,
}

impl GestureFollowers {
    /// Build followers from two callbacks.
    pub fn new(
        on_move: impl Fn(&PointerEventData) + 'static,
        on_up: impl Fn(&PointerEventData) + 'static,
    ) -> Self {
        Self {
            on_move: Rc::new(on_move),
            on_up: Rc::new(on_up),
        }
    }
}

struct ActiveGesture {
    pointer_id: PointerId,
    target: SharedCaptureTarget,
    followers: GestureFollowers,
}

/// One pointer gesture at a time for a component. A gesture ends on release,
/// on cancel, or when a new press supersedes it; `reset` runs at each of
/// those ends so the component clears its preview. [`GestureOwner::stop`]
/// corresponds to unmounting mid-gesture: ownership ends without a reset.
pub struct GestureOwner {
    reset: Rc<dyn Fn()>,
    active: Option<ActiveGesture>,
}

impl GestureOwner {
    /// Create an owner whose `reset` clears the component's gesture preview.
    pub fn new(reset: impl Fn() + 'static) -> Self {
        Self {
            reset: Rc::new(reset),
            active: None,
        }
    }

    /// Whether a gesture is currently in flight.
    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// The owning pointer, while one is in flight.
    pub fn active_pointer(&self) -> Option<PointerId> {
        self.active.as_ref().map(|active| active.pointer_id)
    }

    fn settle(&mut self) -> Option<ActiveGesture> {
        let active = self.active.take()?;
        release_target_marker(&active.target, active.pointer_id);
        (self.reset)();
        Some(active)
    }

    /// End the in-flight gesture as a superseding press or cancellation does:
    /// ownership is removed and the preview resets. Returns whether one ended.
    pub fn end(&mut self) -> bool {
        self.settle().is_some()
    }

    /// End ownership without resetting, matching listener removal on unmount.
    pub fn stop(&mut self) -> bool {
        let Some(active) = self.active.take() else {
            return false;
        };
        release_target_marker(&active.target, active.pointer_id);
        true
    }

    /// Start a gesture from the target a press landed on. A previous gesture
    /// ends first, with the same stop-then-reset ordering as `useGesture`.
    pub fn begin(
        &mut self,
        target: SharedCaptureTarget,
        pointer_id: PointerId,
        followers: GestureFollowers,
    ) {
        self.end();
        claim_target(&target, pointer_id);
        self.active = Some(ActiveGesture {
            pointer_id,
            target,
            followers,
        });
    }

    /// Forward a pointer-move event. Only the owning pointer counts.
    pub fn pointer_move(&mut self, event: &PointerEventData) -> bool {
        let Some(active) = &self.active else {
            return false;
        };
        if active.pointer_id != event.pointer_id {
            return false;
        }
        (active.followers.on_move)(event);
        true
    }

    /// Forward a pointer-up event. For the owning pointer, capture ownership
    /// and reset run before the release callback, exactly as the window
    /// listener ordering pins in the TypeScript implementation.
    pub fn pointer_up(&mut self, event: &PointerEventData) -> bool {
        let owns = self
            .active
            .as_ref()
            .is_some_and(|active| active.pointer_id == event.pointer_id);
        if !owns {
            return false;
        }
        let Some(active) = self.settle() else {
            return false;
        };
        (active.followers.on_up)(event);
        true
    }

    /// Forward a pointer-cancel event. Cancellation ends and resets the
    /// gesture without an up callback.
    pub fn pointer_cancel(&mut self, pointer_id: PointerId) -> bool {
        let owns = self
            .active
            .as_ref()
            .is_some_and(|active| active.pointer_id == pointer_id);
        owns && self.end()
    }
}
