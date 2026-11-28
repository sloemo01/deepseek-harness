//! Wheel/drag hand-off between the sidebar viewport and the section scroller
//! (`scroll-handoff.ts`).
//!
//! The TypeScript implementation listens to DOM events. This port keeps the
//! exact ordering, clamping, gesture continuation, momentum, edge-band velocity,
//! staleness, and maximum-frame-step semantics in a platform-neutral model. A
//! GPUI adapter supplies the same measurements and hit fact (`target_in_scroller`)
//! for each wheel event; no DOM types cross the boundary.

use std::cell::RefCell;
use std::rc::Rc;

use crate::units::u168c::ScrollerTarget;

/// Wheel events closer together than this belong to one gesture, including momentum.
pub const GESTURE_GAP_MS: f64 = 100.0;
/// Distance from the visible scrolling area's top/bottom edge within which a drag scrolls.
pub const DRAG_EDGE_PX: f64 = 48.0;
/// Drag scrolling speed on or past an edge; it falls linearly to zero across the band.
pub const DRAG_MAX_SPEED_PX_PER_MS: f64 = 1.0;
/// A drag sending no `dragover` for this long has implicitly left.
pub const DRAG_STALE_MS: f64 = 600.0;
/// Longest interval one drag frame scrolls for, so a delayed frame does not jump.
pub const DRAG_MAX_STEP_MS: f64 = 50.0;

/// DOM wheel delta modes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WheelDeltaMode {
    #[default]
    Pixel,
    Line,
    Page,
}

/// Native-adapter wheel facts needed by the hand-off decision.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelInput {
    pub delta_x: f64,
    pub delta_y: f64,
    pub delta_mode: WheelDeltaMode,
    pub ctrl_key: bool,
    pub cancelable: bool,
    pub default_prevented: bool,
    /// Milliseconds on the same monotonic clock across a gesture.
    pub time_stamp: f64,
    /// Whether the event target is inside the bound section scroller.
    pub target_in_scroller: bool,
}

impl WheelInput {
    pub fn new(delta_y: f64, time_stamp: f64, target_in_scroller: bool) -> Self {
        Self {
            delta_x: 0.0,
            delta_y,
            delta_mode: WheelDeltaMode::Pixel,
            ctrl_key: false,
            cancelable: true,
            default_prevented: false,
            time_stamp,
            target_in_scroller,
        }
    }
}

/// Whether the hand-off consumed the wheel event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelOutcome {
    /// Native scrolling should proceed unchanged.
    Native,
    /// The event must be canceled; both scroll positions were written synchronously.
    Prevented,
}

/// Rectangle facts used by drag edge scrolling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollRect {
    pub top: f64,
    pub bottom: f64,
}

/// A vertical scroll container with browser-compatible clamped `scrollTop` writes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollSurface {
    pub scroll_top: f64,
    pub client_height: f64,
    pub scroll_height: f64,
    pub rect: ScrollRect,
}

impl ScrollSurface {
    /// Create a surface with `max_scroll` pixels of overflow.
    pub fn new(max_scroll: f64, client_height: f64) -> Self {
        Self {
            scroll_top: 0.0,
            client_height,
            scroll_height: client_height + max_scroll,
            rect: ScrollRect {
                top: 0.0,
                bottom: client_height,
            },
        }
    }

    pub fn max_scroll(&self) -> f64 {
        (self.scroll_height - self.client_height).max(0.0)
    }

    /// Browser-compatible write: clamp into `[0, scrollHeight - clientHeight]`.
    pub fn set_scroll_top(&mut self, value: f64) {
        self.scroll_top = value.clamp(0.0, self.max_scroll());
    }

    pub fn with_rect(mut self, top: f64, bottom: f64) -> Self {
        self.rect = ScrollRect { top, bottom };
        self
    }
}

/// Vertical wheel distance in pixels. Pinch-zoom and mostly horizontal events return `None`.
pub fn vertical_wheel_pixels(event: WheelInput, page: f64) -> Option<f64> {
    if event.ctrl_key || event.delta_x.abs() > event.delta_y.abs() {
        return None;
    }
    Some(match event.delta_mode {
        WheelDeltaMode::Line => event.delta_y * 16.0,
        WheelDeltaMode::Page => event.delta_y * page,
        WheelDeltaMode::Pixel => event.delta_y,
    })
}

/// Scroll by `delta`; the write clamps and the moved distance is returned.
pub fn scroll_clamped(element: &mut ScrollSurface, delta: f64) -> f64 {
    let before = element.scroll_top;
    element.set_scroll_top(before + delta);
    element.scroll_top - before
}

/// Scroll `delta` across both elements: down moves the viewport first, up the scroller first.
pub fn scroll_split(
    viewport: &mut ScrollSurface,
    scroller: Option<&mut ScrollSurface>,
    delta: f64,
) {
    let Some(scroller) = scroller else {
        scroll_clamped(viewport, delta);
        return;
    };
    if delta > 0.0 {
        let rest = delta - scroll_clamped(viewport, delta);
        if rest > 0.0 {
            scroll_clamped(scroller, rest);
        }
        return;
    }
    let rest = delta - scroll_clamped(scroller, delta);
    if rest < 0.0 {
        scroll_clamped(viewport, rest);
    }
}

/// Drag scrolling velocity in px/ms for pointer `y`; positive scrolls down.
pub fn drag_velocity(viewport: &ScrollSurface, scroller: Option<&ScrollSurface>, y: f64) -> f64 {
    let outer = viewport.rect;
    let inner = scroller.map_or(outer, |surface| surface.rect);
    let top = outer.top.max(inner.top);
    let bottom = outer.bottom.min(inner.bottom);
    let band = DRAG_EDGE_PX.min((bottom - top) / 2.0);
    if band <= 0.0 {
        return 0.0;
    }
    let speed = |depth: f64| DRAG_MAX_SPEED_PX_PER_MS * depth.div_or_min_band(band);
    if y < top + band {
        return -speed(top + band - y);
    }
    if y > bottom - band {
        return speed(y - (bottom - band));
    }
    0.0
}

trait DivOrMinBand {
    fn div_or_min_band(self, band: f64) -> f64;
}

impl DivOrMinBand for f64 {
    fn div_or_min_band(self, band: f64) -> f64 {
        (self / band).min(1.0)
    }
}

/// Whether the viewport has scrolled the navigation away; sub-pixel remainders count as the end.
pub fn at_end(viewport: &ScrollSurface) -> bool {
    viewport.scroll_height - viewport.client_height - viewport.scroll_top < 1.0
}

#[derive(Clone, Copy, Debug)]
struct DragPoint {
    y: f64,
    at: f64,
}

#[derive(Debug)]
struct HandoffState {
    viewport_target: Option<ScrollerTarget>,
    scroller_target: Option<ScrollerTarget>,
    last_split: f64,
    drag: Option<DragPoint>,
    frame_active: bool,
    last_frame: f64,
}

impl Default for HandoffState {
    fn default() -> Self {
        Self {
            viewport_target: None,
            scroller_target: None,
            last_split: f64::NEG_INFINITY,
            drag: None,
            frame_active: false,
            last_frame: 0.0,
        }
    }
}

/// Stable binding handed to every `useSectionScroller()` caller.
///
/// Cloning this value preserves the same shared hand-off state, which is the
/// native equivalent of the source returning the same `sectionScroller` object.
#[derive(Clone)]
pub struct SectionScrollerBinding {
    state: Rc<RefCell<HandoffState>>,
}

impl SectionScrollerBinding {
    pub fn bind_scroller_ref(&self, target: Option<ScrollerTarget>) {
        self.state.borrow_mut().scroller_target = target;
    }

    /// Test/integration hook: whether this binding shares a hand-off state.
    pub fn shares_state(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.state, &other.state)
    }
}

/// Sidebar-owned state of one hand-off.
#[derive(Clone)]
pub struct ScrollHandoff {
    state: Rc<RefCell<HandoffState>>,
    section_scroller: SectionScrollerBinding,
}

impl Default for ScrollHandoff {
    fn default() -> Self {
        create_scroll_handoff()
    }
}

impl ScrollHandoff {
    /// Ref callback for the sidebar viewport. Rebinding releases the previous listener
    /// and unbinding cancels the drag frame loop.
    pub fn bind_viewport_ref(&self, target: Option<ScrollerTarget>) {
        let mut state = self.state.borrow_mut();
        state.drag = None;
        state.frame_active = false;
        state.viewport_target = target;
    }

    /// Hook handed to the `sidebar.workspaces` occupant through hookContext.
    pub fn use_section_scroller(&self) -> SectionScrollerBinding {
        self.section_scroller.clone()
    }

    /// Handle one wheel event over the viewport. `scroller` must be the currently bound
    /// section scroller when one exists; the binding state still controls whether the
    /// hand-off is active, matching the source's `scroller === null` guard.
    pub fn handle_wheel(
        &self,
        viewport: &mut ScrollSurface,
        scroller: &mut ScrollSurface,
        event: WheelInput,
    ) -> WheelOutcome {
        let bound = self.state.borrow().scroller_target.is_some();
        if !bound || event.default_prevented {
            return WheelOutcome::Native;
        }
        let Some(delta) = vertical_wheel_pixels(event, viewport.client_height) else {
            return WheelOutcome::Native;
        };
        if delta == 0.0 {
            return WheelOutcome::Native;
        }
        let continuing = {
            let state = self.state.borrow();
            event.cancelable && event.time_stamp - state.last_split < GESTURE_GAP_MS
        };
        if !continuing {
            let native = at_end(viewport) && event.target_in_scroller;
            if native && (delta > 0.0 || scroller.scroll_top + delta >= 0.0) {
                return WheelOutcome::Native;
            }
            if !event.cancelable {
                if native {
                    scroll_clamped(viewport, delta + scroller.scroll_top);
                }
                return WheelOutcome::Native;
            }
        }
        self.state.borrow_mut().last_split = event.time_stamp;
        scroll_split(viewport, Some(scroller), delta);
        WheelOutcome::Prevented
    }

    /// Record the newest dragover point and start the single frame loop when it can scroll.
    /// Returns whether a frame is active after the event.
    pub fn drag_over(
        &self,
        viewport: &ScrollSurface,
        scroller: Option<&ScrollSurface>,
        y: f64,
        now: f64,
    ) -> bool {
        let mut state = self.state.borrow_mut();
        state.drag = Some(DragPoint { y, at: now });
        if state.frame_active || drag_velocity(viewport, scroller, y) == 0.0 {
            return state.frame_active;
        }
        state.last_frame = now;
        state.frame_active = true;
        true
    }

    /// Run one animation frame. Returns whether another frame should be requested.
    pub fn drag_step(
        &self,
        viewport: &mut ScrollSurface,
        scroller: Option<&mut ScrollSurface>,
        now: f64,
    ) -> bool {
        let (point, last_frame) = {
            let mut state = self.state.borrow_mut();
            state.frame_active = false;
            let Some(point) = state.drag else {
                return false;
            };
            if now - point.at > DRAG_STALE_MS {
                state.drag = None;
                return false;
            }
            (point, state.last_frame)
        };
        let velocity = drag_velocity(viewport, scroller.as_deref(), point.y);
        if velocity == 0.0 {
            return false;
        }
        let elapsed = (now - last_frame).max(0.0).min(DRAG_MAX_STEP_MS);
        scroll_split(viewport, scroller, velocity * elapsed);
        let mut state = self.state.borrow_mut();
        state.last_frame = now;
        state.frame_active = true;
        true
    }

    /// `drop`/`dragend`, or `dragleave` whose related target is outside the viewport.
    pub fn stop_drag(&self) {
        let mut state = self.state.borrow_mut();
        state.drag = None;
        state.frame_active = false;
    }

    /// Handle dragleave using the containment fact supplied by the native adapter.
    pub fn drag_leave(&self, related_target_inside_viewport: bool) {
        if !related_target_inside_viewport {
            self.stop_drag();
        }
    }

    pub fn drag_frame_active(&self) -> bool {
        self.state.borrow().frame_active
    }

    pub fn viewport_bound(&self) -> bool {
        self.state.borrow().viewport_target.is_some()
    }

    pub fn scroller_bound(&self) -> bool {
        self.state.borrow().scroller_target.is_some()
    }
}

/// Create the hand-off for one sidebar render tree.
pub fn create_scroll_handoff() -> ScrollHandoff {
    let state = Rc::new(RefCell::new(HandoffState::default()));
    ScrollHandoff {
        section_scroller: SectionScrollerBinding {
            state: Rc::clone(&state),
        },
        state,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> (ScrollHandoff, ScrollSurface, ScrollSurface) {
        let handoff = create_scroll_handoff();
        let viewport = ScrollSurface::new(130.0, 400.0);
        let scroller = ScrollSurface::new(500.0, 300.0);
        handoff.bind_viewport_ref(Some(1));
        handoff.use_section_scroller().bind_scroller_ref(Some(2));
        (handoff, viewport, scroller)
    }

    fn wheel(delta: f64) -> WheelInput {
        WheelInput::new(delta, 0.0, true)
    }

    #[test]
    fn downward_event_moves_navigation_before_section_scroller() {
        let (handoff, mut viewport, mut scroller) = pair();
        assert_eq!(
            handoff.handle_wheel(&mut viewport, &mut scroller, wheel(200.0)),
            WheelOutcome::Prevented
        );
        assert_eq!(viewport.scroll_top, 130.0);
        assert_eq!(scroller.scroll_top, 70.0);
    }

    #[test]
    fn navigation_absorbs_short_downward_distance() {
        let (handoff, mut viewport, mut scroller) = pair();
        handoff.handle_wheel(&mut viewport, &mut scroller, wheel(40.0));
        assert_eq!(viewport.scroll_top, 40.0);
        assert_eq!(scroller.scroll_top, 0.0);
    }

    #[test]
    fn native_scrolling_inside_section_once_navigation_is_gone() {
        let (handoff, mut viewport, mut scroller) = pair();
        viewport.set_scroll_top(130.0);
        scroller.set_scroll_top(70.0);
        assert_eq!(
            handoff.handle_wheel(&mut viewport, &mut scroller, wheel(100.0)),
            WheelOutcome::Native
        );
        let mut up = wheel(-50.0);
        up.time_stamp = 1000.0;
        assert_eq!(
            handoff.handle_wheel(&mut viewport, &mut scroller, up),
            WheelOutcome::Native
        );
        assert_eq!(viewport.scroll_top, 130.0);
        assert_eq!(scroller.scroll_top, 70.0);
    }

    #[test]
    fn events_outside_section_are_split() {
        let (handoff, mut viewport, mut scroller) = pair();
        viewport.set_scroll_top(130.0);
        let mut event = wheel(80.0);
        event.target_in_scroller = false;
        assert_eq!(
            handoff.handle_wheel(&mut viewport, &mut scroller, event),
            WheelOutcome::Prevented
        );
        assert_eq!(scroller.scroll_top, 80.0);
        let mut up = wheel(-50.0);
        up.target_in_scroller = false;
        up.time_stamp = 20.0;
        handoff.handle_wheel(&mut viewport, &mut scroller, up);
        assert_eq!(scroller.scroll_top, 30.0);
        assert_eq!(viewport.scroll_top, 130.0);
    }

    #[test]
    fn upward_returns_section_to_top_before_navigation_reappears() {
        let (handoff, mut viewport, mut scroller) = pair();
        viewport.set_scroll_top(130.0);
        scroller.set_scroll_top(70.0);
        assert_eq!(
            handoff.handle_wheel(&mut viewport, &mut scroller, wheel(-100.0)),
            WheelOutcome::Prevented
        );
        assert_eq!(scroller.scroll_top, 0.0);
        assert_eq!(viewport.scroll_top, 100.0);
        handoff.handle_wheel(&mut viewport, &mut scroller, wheel(-30.0));
        assert_eq!(viewport.scroll_top, 70.0);
    }

    #[test]
    fn uncancelable_native_gesture_gives_viewport_rest_at_section_top() {
        let (handoff, mut viewport, mut scroller) = pair();
        viewport.set_scroll_top(130.0);
        scroller.set_scroll_top(20.0);
        let mut event = wheel(-50.0);
        event.cancelable = false;
        assert_eq!(
            handoff.handle_wheel(&mut viewport, &mut scroller, event),
            WheelOutcome::Native
        );
        assert_eq!(viewport.scroll_top, 100.0);
        assert_eq!(scroller.scroll_top, 20.0);
    }

    #[test]
    fn split_gesture_continues_through_momentum_then_new_gesture_is_native() {
        let (handoff, mut viewport, mut scroller) = pair();
        viewport.set_scroll_top(100.0);
        let first = WheelInput::new(60.0, 1000.0, true);
        assert_eq!(
            handoff.handle_wheel(&mut viewport, &mut scroller, first),
            WheelOutcome::Prevented
        );
        assert_eq!(viewport.scroll_top, 130.0);
        assert_eq!(scroller.scroll_top, 30.0);
        let second = WheelInput::new(40.0, 1016.0, true);
        assert_eq!(
            handoff.handle_wheel(&mut viewport, &mut scroller, second),
            WheelOutcome::Prevented
        );
        assert_eq!(scroller.scroll_top, 70.0);
        let third = WheelInput::new(40.0, 1200.0, true);
        assert_eq!(
            handoff.handle_wheel(&mut viewport, &mut scroller, third),
            WheelOutcome::Native
        );
        assert_eq!(scroller.scroll_top, 70.0);
    }

    #[test]
    fn line_and_page_deltas_convert_to_pixels() {
        let (handoff, mut viewport, mut scroller) = pair();
        let mut line = wheel(2.0);
        line.target_in_scroller = false;
        line.delta_mode = WheelDeltaMode::Line;
        handoff.handle_wheel(&mut viewport, &mut scroller, line);
        assert_eq!(viewport.scroll_top, 32.0);
        let mut page = wheel(-0.05);
        page.target_in_scroller = false;
        page.delta_mode = WheelDeltaMode::Page;
        handoff.handle_wheel(&mut viewport, &mut scroller, page);
        assert_eq!(viewport.scroll_top, 12.0);
    }

    #[test]
    fn pinch_horizontal_zero_prevented_and_unbound_events_keep_native() {
        let (handoff, mut viewport, mut scroller) = pair();
        for mut event in [wheel(40.0), wheel(40.0), wheel(0.0)] {
            if event.delta_y == 40.0 && event.delta_x == 0.0 && !event.ctrl_key {
                event.delta_x = 60.0;
            }
            assert_eq!(
                handoff.handle_wheel(&mut viewport, &mut scroller, event),
                WheelOutcome::Native
            );
        }
        let mut ctrl = wheel(40.0);
        ctrl.ctrl_key = true;
        assert_eq!(
            handoff.handle_wheel(&mut viewport, &mut scroller, ctrl),
            WheelOutcome::Native
        );
        handoff.use_section_scroller().bind_scroller_ref(None);
        assert_eq!(
            handoff.handle_wheel(&mut viewport, &mut scroller, wheel(40.0)),
            WheelOutcome::Native
        );
        assert_eq!(viewport.scroll_top, 0.0);
        assert_eq!(scroller.scroll_top, 0.0);
    }

    fn drag_pair() -> (ScrollHandoff, ScrollSurface, ScrollSurface) {
        let (handoff, viewport, scroller) = pair();
        (
            handoff,
            viewport.with_rect(0.0, 600.0),
            scroller.with_rect(140.0, 900.0),
        )
    }

    #[test]
    fn drag_at_bottom_edge_moves_navigation_then_section() {
        let (handoff, mut viewport, mut scroller) = drag_pair();
        assert!(handoff.drag_over(&viewport, Some(&scroller), 600.0, 1000.0));
        assert!(handoff.drag_step(&mut viewport, Some(&mut scroller), 1050.0));
        assert_eq!(viewport.scroll_top, 50.0);
        assert!(handoff.drag_step(&mut viewport, Some(&mut scroller), 1150.0));
        assert_eq!(viewport.scroll_top, 100.0);
        assert!(handoff.drag_step(&mut viewport, Some(&mut scroller), 1200.0));
        assert_eq!(viewport.scroll_top, 130.0);
        assert_eq!(scroller.scroll_top, 20.0);
    }

    #[test]
    fn drag_slows_inside_edge_band_and_stops_outside_it() {
        let (handoff, mut viewport, mut scroller) = drag_pair();
        handoff.drag_over(&viewport, Some(&scroller), 576.0, 1000.0);
        handoff.drag_step(&mut viewport, Some(&mut scroller), 1040.0);
        assert_eq!(viewport.scroll_top, 20.0);
        handoff.drag_over(&viewport, Some(&scroller), 300.0, 1040.0);
        assert!(!handoff.drag_step(&mut viewport, Some(&mut scroller), 1080.0));
        assert!(!handoff.drag_over(&viewport, Some(&scroller), 300.0, 1080.0));
        assert_eq!(viewport.scroll_top, 20.0);
    }

    #[test]
    fn drag_top_edge_returns_section_before_navigation() {
        let (handoff, mut viewport, mut scroller) = drag_pair();
        viewport.set_scroll_top(130.0);
        scroller.set_scroll_top(30.0);
        handoff.drag_over(&viewport, Some(&scroller), 100.0, 1000.0);
        handoff.drag_step(&mut viewport, Some(&mut scroller), 1050.0);
        assert_eq!(scroller.scroll_top, 0.0);
        assert_eq!(viewport.scroll_top, 110.0);
    }

    #[test]
    fn drag_stops_after_stale_gap_or_explicit_end_and_rebind() {
        let (handoff, mut viewport, mut scroller) = drag_pair();
        handoff.drag_over(&viewport, Some(&scroller), 600.0, 1000.0);
        assert!(handoff.drag_frame_active());
        handoff.drag_leave(false);
        assert!(!handoff.drag_frame_active());
        handoff.drag_over(&viewport, Some(&scroller), 600.0, 1000.0);
        handoff.drag_step(&mut viewport, Some(&mut scroller), 1050.0);
        assert!(!handoff.drag_step(&mut viewport, Some(&mut scroller), 1751.0));
        assert_eq!(viewport.scroll_top, 50.0);
        handoff.drag_over(&viewport, Some(&scroller), 600.0, 1800.0);
        handoff.bind_viewport_ref(None);
        assert!(!handoff.drag_frame_active());
    }

    #[test]
    fn every_caller_shares_one_scroller_binding_state() {
        let handoff = create_scroll_handoff();
        assert!(
            handoff
                .use_section_scroller()
                .shares_state(&handoff.use_section_scroller())
        );
    }
}
