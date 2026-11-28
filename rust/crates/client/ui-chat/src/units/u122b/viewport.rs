//! Turn-aware scrollport geometry and paging policy (`use-chat-viewport.ts`).
//!
//! Exact port of `ChatViewport`, with DOM access mediated by
//! [`ChatSurface`](super::surface::ChatSurface) and frame-clock ownership left
//! to the native adapter: the adapter owns *when* fold batches tick (GPUI
//! frame callbacks) and *how* box writes land (row layout writes); this module
//! owns every geometric and policy decision the TypeScript oracle makes, in
//! the same order, with the same constants.
//!
//! Reading the oracle: method-for-method correspondence is documented on each
//! item. `attach`/`detach` listener registration is the adapter's
//! responsibility; event handlers (`on_scroll`, `on_scroll_end`, `on_intent`,
//! history input tracking) are exposed for the adapter to invoke from GPUI
//! event plumbing.

use std::collections::BTreeSet;

use super::surface::{ChatSurface, Rect, ViewportMetrics, scroll_metrics};
use crate::units::u115a::scroll::ChatScrollPosition;

/// Scroll geometry attributed against the last acknowledged position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportScroll {
    pub metrics: ViewportMetrics,
    pub moved_by_reader: bool,
}

/// Actual clamped scroll result, including any known semantic anchor and turn.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewportLanding {
    pub metrics: ViewportMetrics,
    pub position: Option<ChatScrollPosition>,
    pub turn: Option<i64>,
}

/// Business policy callbacks (`ViewportEvents`).
///
/// The default implementation of every method is a no-op, matching the
/// oracle's optional `intent`/`history` members.
pub trait ViewportEvents {
    fn scroll(&mut self, _event: ViewportScroll) {}
    fn scroll_end(&mut self, _outer: bool) {}
    fn resize(&mut self) {}
    fn interact(&mut self) {}
    /// Any reading gesture, before paging ownership is consulted.
    fn intent(&mut self) {}
    /// Recheck a prepared history page after an input or transition settles.
    fn history(&mut self) {}
}

/// Reading policy that fold batches consult and report tail landings to.
pub trait FoldReader {
    /// Follow intent at batch start selects the tail landing.
    fn follow_active(&self) -> bool;
    /// Whether a native follow animation is outstanding.
    fn follow_animating(&self) -> bool;
    /// Commit follow intent (`follow.setFollowing`).
    fn set_following(&mut self, active: bool);
    /// The actual geometry after a batch landed at the tail.
    fn landed_at_tail(&mut self, landing: &ViewportLanding);
    /// Whether reader movement awaits sampling; until then follow intent is
    /// undecided.
    fn pending(&self) -> bool;
}

/// A top-level row a closing shrink may keep still, measured before the rows
/// close (`ShrinkAnchor`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShrinkAnchor<Row> {
    pub element: Row,
    /// Distance from the row's top to the end of the content last painted.
    pub from_end: f64,
}

/// Layout measured at the first instant hide of a commit (`ClosingLayout`).
#[derive(Clone, Debug, PartialEq)]
pub struct ClosingLayout<Row> {
    /// The first visible row, then the rows above it within one scrollport.
    pub rows: Vec<ShrinkAnchor<Row>>,
    /// Content height without fold room when the rows were measured.
    pub content: f64,
}

/// Retained paging anchor with its inner/outer offsets (`PagingPosition`).
#[derive(Clone, Debug, PartialEq)]
pub struct PagingPosition<Row> {
    pub row: Row,
    pub position: ChatScrollPosition,
    /// Inner step-process scrolling membership.
    pub group: Option<PagingGroup<Row>>,
}

/// Inner group-body paging facts (`PagingPosition['group']`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PagingGroup<Row> {
    pub body: Row,
    pub content: Row,
    /// Offset of the retained row's top within the body at capture time.
    pub top: f64,
}

/// Keyboard keys the oracle treats as reading intents.
pub const SCROLL_KEYS: &[&str] = &[
    "ArrowUp",
    "ArrowDown",
    "PageUp",
    "PageDown",
    "Home",
    "End",
    " ",
];

/// Consumption behavior for a prepared history page (`historyConsumption`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryConsumption {
    Motion,
    Touch,
    Pointer,
    InnerScroll,
    Unavailable,
    Native,
    Preserve,
    Prepend,
}

/// Decision for one outer-scroll event (`onScroll`).
#[derive(Clone, Debug, PartialEq)]
pub enum ViewportScrollEvent {
    /// The viewport's own write echoed back; dispatch nothing.
    OwnWrite,
    /// Paging ownership is held: report a resize concern instead.
    Resize,
    /// A reader scroll sample to dispatch.
    Scroll(ViewportScroll),
}

/// Decision for one reading-intent event (`onIntent`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewportIntent {
    /// The adapter fires its intent callback.
    pub intent: bool,
    /// Retained paging ownership dropped: the adapter fires interact.
    pub interact: bool,
}

/// Motion facts the viewport needs from the fold/transition layer.
///
/// Narrow facade over the flow-motion state machine: the adapter's motion
/// integration reports whether transitions or batches are active. (The exact
/// batch math lives in [`super::motion`]; scheduling is adapter-owned.)
pub trait MotionState {
    /// Owned transitions or a scheduled/running/settling batch remain active.
    fn active(&self) -> bool;
    /// A row owned by this viewport is closing.
    fn fold_active(&self) -> bool;
    /// A fold batch runs, or one is scheduled for this commit's closing rows.
    fn input_active(&self) -> bool;
}

/// One navigation item's identity facts (`ChatSnapshot['navigation']['items']`).
#[derive(Clone, Debug, PartialEq)]
pub struct ViewportTurnItem {
    pub turn: i64,
    pub anchor_key: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Observation {
    top: f64,
}

impl Default for Observation {
    fn default() -> Self {
        Self { top: 0.0 }
    }
}

/// Owns one Chat scrollport's geometry policy, paging ownership, and fold
/// batch drivers (`ChatViewport`).
///
/// Unlike the oracle the viewport does not own the surface: the native
/// adapter owns row layout and the scroll handle and passes `&mut impl
/// ChatSurface` into each operation, so the exact read/write ordering of the
/// oracle is preserved without a DOM.
pub struct ChatViewport<Row> {
    turns: Vec<ViewportTurnItem>,
    observation_top: f64,
    landing: Option<ViewportLanding>,
    /// Content height without fold room at the latest size observation.
    settled_content: f64,
    /// Rows measured before an instant close; see `measure_closing`.
    closing: Option<ClosingLayout<Row>>,
    /// Whether the closing measurement is still within its consumption frame.
    closing_live: bool,
    /// The pending or running fold batch lands at the tail.
    tail_requested: bool,
    /// The tail request came from the reader's own input.
    tail_input: bool,
    history_height: f64,
    history_scrolling_len: usize,
    history_scrolling_outer_only: bool,
    history_pointer: bool,
    history_touch: bool,
    history_edge_distance: Option<f64>,
    /// Retained paging anchor, or None outside ownership (`paging`).
    paging: Option<PagingPosition<Row>>,
    /// One-shot prepend anchor awaiting a committed page (`historyPrepend`).
    history_prepend: Option<PagingPosition<Row>>,
}

impl<Row: Copy + Eq + std::fmt::Debug> Default for ChatViewport<Row> {
    fn default() -> Self {
        Self::new()
    }
}

impl<Row: Copy + Eq + std::fmt::Debug> ChatViewport<Row> {
    pub fn new() -> Self {
        Self {
            turns: Vec::new(),
            observation_top: 0.0,
            landing: None,
            settled_content: 0.0,
            closing: None,
            closing_live: false,
            tail_requested: false,
            tail_input: false,
            history_height: 0.0,
            history_scrolling_len: 0,
            history_scrolling_outer_only: true,
            history_pointer: false,
            history_touch: false,
            history_edge_distance: None,
            paging: None,
            history_prepend: None,
        }
    }

    /// Reset all observations for a detached view (`detach`).
    pub fn detach(&mut self) {
        self.landing = None;
        self.observation_top = 0.0;
        self.closing = None;
        self.closing_live = false;
        self.tail_requested = false;
        self.tail_input = false;
        self.turns.clear();
        self.history_height = 0.0;
        self.history_scrolling_len = 0;
        self.history_scrolling_outer_only = true;
        self.history_pointer = false;
        self.history_touch = false;
        self.history_edge_distance = None;
        self.paging = None;
        self.history_prepend = None;
    }

    /// Adopt the loaded turn anchors without querying layout (`updateTurns`).
    pub fn update_turns(&mut self, turns: Vec<ViewportTurnItem>) {
        self.turns = turns;
    }

    /// The latest loaded turn, or None for an empty window (`latestTurn`).
    pub fn latest_turn(&self) -> Option<i64> {
        self.turns.last().map(|item| item.turn)
    }

    /// Discard geometry-dependent landing knowledge (`invalidate`).
    pub fn invalidate(&mut self) {
        self.landing = None;
    }

    /// Accept a sampled reader position without retaining a known landing.
    pub fn acknowledge<S: ChatSurface>(&mut self, surface: &mut S, metrics: ViewportMetrics) {
        self.observation_top = metrics.top;
        self.landing = None;
        self.reclaim_below(surface);
    }

    /// Compare the current scroll geometry with the last acknowledged
    /// position (`readScroll`).
    pub fn read_scroll<S: ChatSurface>(&self, surface: &S) -> ViewportScroll {
        let metrics = scroll_metrics(surface);
        ViewportScroll {
            metrics,
            moved_by_reader: (metrics.top - self.observation_top.min(metrics.floor)).abs() > 0.5,
        }
    }

    /// Give reserved room back after acknowledged scrolling or content growth
    /// without clamping the reader (`reclaimBelow`).
    ///
    /// `motion_fold_active` reports the fold layer's state; `moved_by_reader`
    /// is the current attribution sample (the oracle re-reads it here).
    pub fn reclaim_below<S: ChatSurface>(&mut self, surface: &mut S) {
        self.reclaim_below_impl(surface, false, None);
    }

    /// `reclaimBelow` with explicit motion/attribution inputs for callers
    /// that already know them.
    pub fn reclaim_below_impl<S: ChatSurface>(
        &mut self,
        surface: &mut S,
        fold_active: bool,
        moved_by_reader: Option<bool>,
    ) {
        let current = surface.spacer_height();
        if current == 0.0 || fold_active {
            return;
        }
        let metrics = scroll_metrics(surface);
        let moved = moved_by_reader
            .unwrap_or_else(|| (metrics.top - self.observation_top.min(metrics.floor)).abs() > 0.5);
        // Trimming the range before sampling could misclassify a reader's
        // move as a layout clamp.
        if moved {
            return;
        }
        let floor_without_spacer = metrics.floor - current;
        let next = current.min((metrics.top - floor_without_spacer).max(0.0));
        write_spacer(surface, next);
    }

    /// Clear fold reservations after a display-mode change (`resetBelow`).
    pub fn reset_below<S: ChatSurface>(&mut self, surface: &mut S) {
        self.drop_closing();
        write_spacer(surface, 0.0);
        self.invalidate();
    }

    fn drop_closing(&mut self) {
        self.closing = None;
        self.closing_live = false;
    }

    /// `setSpacer` write semantics: non-positive heights clear the room.
    pub fn tail_requested(&self) -> bool {
        self.tail_requested
    }

    /// Request that the pending or running fold batch land at the tail
    /// (`followInputFold`).
    ///
    /// @returns whether a fold owns the tail movement. The caller must have
    /// already interrupted any outstanding native follow animation through
    /// [`ChatViewport::interrupt_follow`].
    pub fn follow_input_fold(&mut self, input_active: bool, input: bool) -> bool {
        // Rows still closing on transitions after a batch have no batch to
        // consume the request; the caller passes `motion.inputActive()`.
        if !input_active {
            return false;
        }
        self.tail_requested = true;
        self.tail_input |= input;
        true
    }

    /// Stop an outstanding native follow animation at its current position
    /// before a reading gesture (`interruptFollow` bookkeeping).
    pub fn interrupt_follow<S: ChatSurface>(
        &mut self,
        surface: &S,
        animating: bool,
    ) -> Option<ViewportMetrics> {
        if !animating {
            return None;
        }
        let metrics = scroll_metrics(surface);
        self.observation_top = metrics.top;
        self.landing = None;
        Some(metrics)
    }

    // -- history input state ----------------------------------------------------

    /// Track the history control distance for request-distance checks
    /// (`setHistoryEdge` + the resize observation's height sample).
    pub fn set_history_edge(&mut self, distance: Option<f64>) {
        self.history_edge_distance = distance;
    }

    /// The size observation's scroller height sample.
    pub fn observe_history_height(&mut self, height: f64) {
        self.history_height = height;
    }

    /// Confirm the actual history distance immediately before an automatic
    /// request (`confirmHistoryStart`).
    pub fn confirm_history_start(&self) -> bool {
        match self.history_edge_distance {
            Some(distance) if self.history_height > 0.0 => distance <= self.history_height * 2.0,
            _ => false,
        }
    }

    /// Whether a touch or pointer remains down (`historyInputHeld`).
    pub fn history_input_held(&self) -> bool {
        self.history_touch || self.history_pointer
    }

    /// `onHistoryPointerDown` / `onHistoryTouch` state.
    pub fn history_pointer_down(&mut self) {
        self.history_pointer = true;
    }

    /// `onHistoryTouch` state.
    pub fn history_touch_start(&mut self) {
        self.history_touch = true;
    }

    /// `onHistoryRelease` state folding.
    pub fn history_release(&mut self, pointer: bool, touch_active: bool) {
        if pointer {
            self.history_pointer = false;
        }
        self.history_touch = touch_active;
    }

    /// Track a scrolling inner/outer target (`onHistoryScroll`).
    pub fn note_history_scroll(&mut self, outer: bool) {
        // The DOM oracle tracks a set of event targets; the native port
        // keeps the cardinality plus outer-only membership the consumption
        // classifier reads.
        if self.history_scrolling_len == 0 {
            self.history_scrolling_len = 1;
            self.history_scrolling_outer_only = outer;
        } else {
            let same = self.history_scrolling_len == 1
                && self.history_scrolling_outer_only == outer
                || (self.history_scrolling_len == 1 && outer && self.history_scrolling_outer_only);
            if !same {
                self.history_scrolling_len = 2;
                self.history_scrolling_outer_only = false;
            }
        }
    }

    /// `onScrollEnd`/`pruneHistoryScrolling` removal of one scrolling target.
    pub fn note_history_scroll_end(&mut self, outer: bool) {
        if self.history_scrolling_len == 0 {
            return;
        }
        if self.history_scrolling_len == 1 {
            self.history_scrolling_len = 0;
            self.history_scrolling_outer_only = true;
        } else if !outer {
            self.history_scrolling_len = 1;
            self.history_scrolling_outer_only = true;
        }
    }

    /// Select consumption behavior from current input and motion state
    /// (`historyConsumption`).
    pub fn history_consumption<S: ChatSurface>(
        &self,
        surface: &S,
        motion: &dyn MotionState,
        follow_animating: bool,
        preserving: bool,
    ) -> HistoryConsumption {
        if self.history_touch {
            return HistoryConsumption::Touch;
        }
        let inner_scrolling = self.history_scrolling_len > 0
            && !(self.history_scrolling_len == 1 && self.history_scrolling_outer_only);
        if inner_scrolling {
            return HistoryConsumption::InnerScroll;
        }
        if motion.active() || follow_animating {
            return HistoryConsumption::Motion;
        }
        if self.history_pointer {
            return HistoryConsumption::Pointer;
        }
        if self.history_scrolling_len == 0 {
            return if surface.scroll_top() <= 0.5 {
                HistoryConsumption::Prepend
            } else {
                HistoryConsumption::Preserve
            };
        }
        if preserving || !surface.supports_scroll_anchoring() {
            return HistoryConsumption::Unavailable;
        }
        if surface.scroll_top() <= 0.5 {
            HistoryConsumption::Prepend
        } else {
            HistoryConsumption::Native
        }
    }

    // -- closing compensation -----------------------------------------------------

    /// Keep a following reader's content still after rows closed at once
    /// (`keepAboveClosing`): the first visible row keeps its screen position,
    /// or the first surviving row that followed it on screen, else the nearest
    /// surviving row above it. Room below fills the gap, at most half the
    /// scrollport.
    ///
    /// The caller invokes this from the size observation of the frame that
    /// closed the rows, exactly as the oracle's ResizeObserver callback does.
    pub fn keep_above_closing<S: ChatSurface<Row = Row>>(
        &mut self,
        surface: &mut S,
        follow_active: bool,
        follow_animating: bool,
        reader_pending: bool,
        paging_active: bool,
        motion: &dyn MotionState,
    ) {
        let Some(closing) = self.closing.take() else {
            return;
        };
        self.closing_live = false;
        if !follow_active || follow_animating || reader_pending {
            return;
        }
        if paging_active || motion.fold_active() || motion.input_active() {
            return;
        }
        let content = surface.scroll_height() - surface.spacer_height();
        // Growth in the same commit can outweigh the closed rows; nothing then
        // shrank to compensate.
        if content >= closing.content - 0.5 {
            return;
        }
        let height = surface.client_height();
        let origin = surface.scroller_rect().top - surface.scroll_top();
        let cap = height / 2.0;
        let mut top = content + cap - height;
        for row in &closing.rows {
            if !surface.row_connected(row.element) || surface.row_under_hidden(row.element) {
                continue;
            }
            let rect = surface.row_rect(row.element);
            if rect.height() == 0.0 {
                continue;
            }
            top = rect.top - origin - (height - row.from_end);
            break;
        }
        if top + height - content > cap {
            top = content + cap - height;
        }
        top = top.max(0.0);
        let room = if top == 0.0 {
            0.0
        } else {
            (top + height - content).max(0.0)
        };
        write_spacer(surface, room);
        if surface.scroll_top() != top {
            surface.write_scroll_top(top);
        }
        let metrics = scroll_metrics(surface);
        self.observation_top = metrics.top;
        self.landing = Some(ViewportLanding {
            metrics,
            position: None,
            turn: self.latest_turn(),
        });
    }

    // -- paging preservation ------------------------------------------------------

    /// Compensate inner scrolling first, then the outer scrollport, within
    /// their actual scroll ranges (`applyPaging`).
    ///
    /// The caller resolves the retained row (segmentation can remount the same
    /// semantic row under another group) and passes current measurements.
    pub fn apply_paging<S: ChatSurface<Row = Row>>(
        &mut self,
        surface: &mut S,
        paging: &PagingPosition<S::Row>,
    ) -> ViewportLanding {
        if let Some(group) = paging.group {
            if surface.row_contains(group.body, paging.row) {
                let top = surface.row_rect(paging.row).top - surface.row_rect(group.body).top;
                if let Some((inner_top, _inner_height, inner_floor)) =
                    surface.group_body_metrics(group.body)
                {
                    let target = (inner_top + top - group.top).clamp(0.0, inner_floor);
                    if inner_top != target {
                        // An inner write pauses its bound follow controller so
                        // the reading anchor takes priority; the adapter owns
                        // the controller interaction.
                        surface.write_group_body_scroll(group.body, target);
                    }
                }
            }
        }
        let metrics = scroll_metrics(surface);
        let top = surface.row_rect(paging.row).top - surface.scroller_rect().top;
        let target = metrics.top + top - paging.position.anchor_top;
        let key = paging.position.anchor_key.clone();
        self.write(surface, target, &metrics, None, Some((&key, top)))
    }

    /// Measure one retained row and its inner/outer offsets (`measurePaging`).
    pub fn measure_paging<S: ChatSurface<Row = Row>>(
        &self,
        surface: &S,
        row: S::Row,
        position: Option<ChatScrollPosition>,
        previous_group: Option<PagingGroup<S::Row>>,
    ) -> Option<PagingPosition<S::Row>> {
        let key = surface.row_anchor_key(row)?;
        let top = surface.row_rect(row).top;
        let group = match surface.group_body_of(row) {
            Some(body) => match surface.group_content_of(body) {
                Some(content) => Some(PagingGroup {
                    body,
                    content,
                    top: previous_group
                        .map(|group| group.top)
                        .unwrap_or_else(|| top - surface.row_rect(body).top),
                }),
                None => None,
            },
            None => None,
        };
        Some(PagingPosition {
            row,
            group,
            position: position.unwrap_or_else(|| ChatScrollPosition {
                anchor_key: key,
                anchor_top: top - surface.scroller_rect().top,
                scroll_top: surface.scroll_top(),
            }),
        })
    }

    // -- paging ownership lifecycle ------------------------------------------------

    /// Capture a manual paging anchor without consulting
    /// automatic-consumption blockers (`beginManualPaging`).
    pub fn begin_manual_paging<S: ChatSurface<Row = Row>>(&mut self, surface: &S) {
        if surface.scroll_top() <= 0.5 {
            self.begin_paging(surface);
        } else {
            self.begin_preserving(surface, None);
            if !self.preserving() {
                self.begin_paging(surface);
            }
        }
    }

    /// Retain the first eligible transcript seat in flow order; selection
    /// reads no geometry (`beginPaging`).
    pub fn begin_paging<S: ChatSurface<Row = Row>>(&mut self, surface: &S) {
        self.stop_preserving();
        if let Some(row) = surface.paging_anchor() {
            self.retain(surface, row, None);
        }
    }

    /// Retain one old row and its inner/outer offsets for paging and later
    /// content growth (`beginPreserving`).
    ///
    /// `position` is an explicit landing to retain; None captures the current
    /// reading position exactly as the oracle's default parameter does.
    pub fn begin_preserving<S: ChatSurface<Row = Row>>(
        &mut self,
        surface: &S,
        position: Option<ChatScrollPosition>,
    ) {
        let position = match position {
            Some(position) => Some(position),
            None => self.capture_position(surface),
        };
        self.stop_preserving();
        let Some(position) = position else { return };
        let Some(row) = find_anchor(surface, &position.anchor_key, false) else {
            return;
        };
        self.retain(surface, row, Some(position));
    }

    fn retain<S: ChatSurface<Row = Row>>(
        &mut self,
        surface: &S,
        row: S::Row,
        position: Option<ChatScrollPosition>,
    ) -> Option<PagingPosition<S::Row>> {
        let paging = self.measure_paging(surface, row, position, None)?;
        // The oracle also starts a ResizeObserver on the group content here;
        // the native adapter owns observation and re-invokes `preserve`.
        self.paging = Some(paging.clone());
        Some(paging)
    }

    /// Release paging ownership and its content-size observation
    /// (`stopPreserving`).
    pub fn stop_preserving(&mut self) {
        self.paging = None;
    }

    /// Whether a paging row is retained for subsequent layout changes
    /// (`preserving`).
    pub fn preserving(&self) -> bool {
        self.paging.is_some()
    }

    /// Compensate inner scrolling first, then the outer scrollport, within
    /// their actual scroll ranges (`preserve`).
    ///
    /// @returns the actual landing, or None when no visible retained row
    /// remains.
    pub fn preserve<S: ChatSurface<Row = Row>>(
        &mut self,
        surface: &mut S,
    ) -> Option<ViewportLanding> {
        let paging = self.resolve_paging(surface, self.paging.clone());
        let paging = match paging {
            Some(paging) => paging,
            None => {
                self.stop_preserving();
                return None;
            }
        };
        if Some(&paging) != self.paging.as_ref() {
            self.paging = Some(paging.clone());
        }
        Some(self.apply_paging(surface, &paging))
    }

    /// Re-resolve a retained row: segmentation can remount the same semantic
    /// row under another group; a hidden or emptied row loses ownership
    /// (`resolvePaging`).
    pub fn resolve_paging<S: ChatSurface<Row = Row>>(
        &self,
        surface: &S,
        paging: Option<PagingPosition<S::Row>>,
    ) -> Option<PagingPosition<S::Row>> {
        let mut paging = paging?;
        if !surface.row_connected(paging.row) {
            let replacement = find_anchor(surface, &paging.position.anchor_key, false)?;
            let previous_group = paging.group;
            paging = self.measure_paging(
                surface,
                replacement,
                Some(paging.position.clone()),
                previous_group,
            )?;
        }
        if surface.row_under_hidden(paging.row) || surface.row_empty(paging.row) {
            return None;
        }
        Some(paging)
    }

    // -- history prepend correction ------------------------------------------------

    /// Capture one top-edge prepend anchor without acquiring continuous
    /// scroll ownership (`beginHistoryPrepend`).
    ///
    /// @returns whether an old paging row was captured.
    pub fn begin_history_prepend<S: ChatSurface<Row = Row>>(&mut self, surface: &S) -> bool {
        self.history_prepend = surface
            .paging_anchor()
            .and_then(|row| self.measure_paging(surface, row, None, None));
        self.history_prepend.is_some()
    }

    /// Clear an unapplied one-shot correction when its page was not consumed
    /// (`cancelHistoryPrepend`).
    pub fn cancel_history_prepend(&mut self) {
        self.history_prepend = None;
    }

    /// Correct a committed prepend once, then release positioning ownership
    /// (`finishHistoryPrepend`).
    ///
    /// @returns the compensated landing for reading memory, or None when no
    /// anchor remains.
    pub fn finish_history_prepend<S: ChatSurface<Row = Row>>(
        &mut self,
        surface: &mut S,
    ) -> Option<ViewportLanding> {
        let pending = self.history_prepend.take();
        let paging = self.resolve_paging(surface, pending)?;
        Some(self.apply_paging(surface, &paging))
    }

    // -- scroll/intent event decisions ----------------------------------------------

    /// The outer scroller scrolled (`onScroll` decision core).
    ///
    /// Mirrors the oracle exactly: a scroll landing exactly at the last
    /// acknowledged position is the viewport's own write and is ignored;
    /// while paging ownership is held the event is reported as a resize
    /// concern instead of a reader scroll.
    ///
    /// @returns the event decision for the adapter to dispatch.
    pub fn on_outer_scroll<S: ChatSurface<Row = Row>>(
        &mut self,
        surface: &S,
    ) -> ViewportScrollEvent {
        if self.landing.is_some() && surface.scroll_top() == self.observation_top {
            return ViewportScrollEvent::OwnWrite;
        }
        self.invalidate();
        if self.paging.is_some() {
            return ViewportScrollEvent::Resize;
        }
        ViewportScrollEvent::Scroll(self.read_scroll(surface))
    }

    /// One scrollend reached the outer scroller or an inner process body
    /// (`onScrollEnd` decision core).
    ///
    /// @param outer - whether the ending scroller is the outer scrollport.
    /// @returns whether the adapter should dispatch `scroll_end` with its
    /// outer flag; inner bodies never reclaim room here.
    pub fn on_scroll_end<S: ChatSurface<Row = Row>>(
        &mut self,
        surface: &mut S,
        outer: bool,
    ) -> bool {
        if outer {
            self.reclaim_below(surface);
        }
        true
    }

    /// A reading intent landed outside the composer (`onIntent` decision
    /// core): keydown limited to `SCROLL_KEYS`, pointerdown anywhere outside
    /// the composer seat.
    ///
    /// @returns the decision: whether the adapter fires its intent callback,
    /// and whether retained paging ownership dropped (an interact).
    pub fn on_intent(&mut self) -> ViewportIntent {
        let dropped_paging = self.paging.is_some();
        if dropped_paging {
            self.stop_preserving();
        }
        ViewportIntent {
            intent: true,
            interact: dropped_paging,
        }
    }

    /// Whether one keydown key is a reading intent (`SCROLL_KEYS`).
    pub fn is_scroll_key(key: &str) -> bool {
        SCROLL_KEYS.contains(&key)
    }

    // -- capture and reading positions -----------------------------------------

    /// Binary-search the first visible top-level row at or below the
    /// scrollport top that holds no batch box (`readingReference`).
    pub fn reading_reference<S: ChatSurface<Row = Row>>(&self, surface: &S) -> Option<S::Row> {
        let viewport = surface.scroller_rect();
        let rows = surface.flow_rows();
        // Binary search: first row whose bottom is below the viewport top.
        let mut low = 0usize;
        let mut high = rows.len();
        while low < high {
            let middle = (low + high) / 2;
            if surface.row_rect(rows[middle]).bottom > viewport.top {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        for row in rows.iter().copied().skip(low) {
            if surface.row_hidden(row) {
                continue;
            }
            let rect = surface.row_rect(row);
            if rect.top >= viewport.bottom {
                return None;
            }
            if rect.height() == 0.0 || rect.bottom <= viewport.top {
                continue;
            }
            if surface.row_has_motion(row) {
                continue;
            }
            return Some(row);
        }
        None
    }

    /// Approximate the active Turn by binary-searching outer Node/Group boxes
    /// (`readVisibleTurn`).
    ///
    /// A known landing bypasses measurement while its position is unchanged;
    /// callers pass the landing turn when `metrics.top == observation_top`.
    pub fn read_visible_turn<S: ChatSurface>(
        &self,
        surface: &S,
        metrics: &ViewportMetrics,
    ) -> Option<i64> {
        if let Some(landing) = &self.landing {
            if landing.turn.is_some() && metrics.top == self.observation_top {
                return landing.turn;
            }
        }
        let first = self.turns.first()?;
        let line = surface.scroller_rect().top + (96.0_f64).min(metrics.height * 0.2);
        let rows = surface.flow_rows();
        let mut low = 0usize;
        let mut high = rows.len();
        let mut reading = first.turn;
        while low < high {
            let middle = (low + high) / 2;
            let row = rows[middle];
            if surface.row_rect(row).top > line {
                high = middle;
            } else {
                if let Some(turn) = surface.row_turn(row) {
                    reading = turn;
                }
                low = middle + 1;
            }
        }
        Some(reading)
    }

    /// Capture visible transcript content, excluding Turn controls that
    /// relocate when history expands (`capturePosition`).
    pub fn capture_position<S: ChatSurface<Row = Row>>(
        &self,
        surface: &S,
    ) -> Option<ChatScrollPosition> {
        let viewport = surface.scroller_rect();
        let bottom = surface.composer_top().unwrap_or(viewport.bottom);
        let mut anchor: Option<S::Row> = None;
        if bottom > viewport.top {
            let left = viewport.left;
            let right = viewport.right;
            let x = left + (right - left).max(0.0) / 2.0;
            for row in surface.rows_at_point(x, viewport.top + 1.0) {
                if surface.row_anchor_key(row).is_none() {
                    continue;
                }
                if surface.row_flow_kind(row).as_deref() == Some("turn-process") {
                    continue;
                }
                // An open group's header stays put while older members enter
                // above its body content.
                anchor = Some(match surface.row_group_key(row) {
                    None => row,
                    Some(_) => surface.group_content_anchor(row).unwrap_or(row),
                });
                break;
            }
        }
        if anchor.is_none() {
            let rows = surface.capture_rows();
            let mut low = 0usize;
            let mut high = rows.len();
            while low < high {
                let middle = (low + high) / 2;
                if surface.row_rect(rows[middle]).bottom > viewport.top {
                    high = middle;
                } else {
                    low = middle + 1;
                }
            }
            anchor = match rows.get(low) {
                Some(row) if surface.row_rect(*row).top < bottom => Some(*row),
                _ => rows.first().copied(),
            };
        }
        let anchor = anchor?;
        let key = surface.row_anchor_key(anchor)?;
        Some(ChatScrollPosition {
            anchor_key: key,
            anchor_top: surface.row_rect(anchor).top - viewport.top,
            scroll_top: surface.scroll_top(),
        })
    }

    // -- aligned writes ---------------------------------------------------------

    /// Clamp-write one target and compute the actual landing (`write`).
    pub fn write<S: ChatSurface>(
        &mut self,
        surface: &mut S,
        target: f64,
        metrics: &ViewportMetrics,
        turn: Option<i64>,
        anchor: Option<(&str, f64)>,
    ) -> ViewportLanding {
        let top = target.clamp(0.0, metrics.floor);
        let actual = if top != metrics.top {
            surface.write_scroll_top(top)
        } else {
            surface.scroll_top()
        };
        let landing = ViewportLanding {
            metrics: ViewportMetrics {
                top: actual,
                ..*metrics
            },
            turn,
            position: anchor.map(|(key, anchor_top)| ChatScrollPosition {
                anchor_key: key.to_string(),
                anchor_top: anchor_top - (actual - metrics.top),
                scroll_top: actual,
            }),
        };
        self.observation_top = actual;
        self.landing = Some(landing.clone());
        landing
    }

    /// Align one row below a reading offset and return the clamped landing
    /// (`align`).
    pub fn align<S: ChatSurface<Row = Row>>(
        &mut self,
        surface: &mut S,
        row: S::Row,
        offset: f64,
        turn: Option<i64>,
    ) -> ViewportLanding {
        let metrics = scroll_metrics(surface);
        let top = surface.row_rect(row).top - surface.scroller_rect().top;
        let key = surface.row_anchor_key(row);
        self.write(
            surface,
            metrics.top + top - offset,
            &metrics,
            turn,
            key.as_deref().map(|key| (key, top)),
        )
    }

    /// Align a known loaded turn (`scrollToTurn`). A split Node anchor selects
    /// its first visible part, resolved by the adapter's anchor index.
    pub fn scroll_to_turn<S: ChatSurface<Row = Row>>(
        &mut self,
        surface: &mut S,
        turn: i64,
    ) -> Option<ViewportLanding> {
        let item = self.turns.iter().find(|item| item.turn == turn)?.clone();
        let row = find_anchor(surface, &item.anchor_key, true)?;
        Some(self.align(surface, row, 24.0, Some(turn)))
    }

    /// Align the nearest available fallback for an unavailable turn anchor
    /// (`scrollToTurnAtOrAfter`).
    pub fn scroll_to_turn_at_or_after<S: ChatSurface<Row = Row>>(
        &mut self,
        surface: &mut S,
        turn: i64,
    ) -> Option<ViewportLanding> {
        for row in surface.turn_rows() {
            if let Some(candidate) = surface.row_turn(row) {
                if candidate >= turn {
                    return Some(self.align(surface, row, 24.0, Some(candidate)));
                }
            }
        }
        None
    }

    /// Restore a semantic anchor with a raw-position fallback (`restore`).
    pub fn restore<S: ChatSurface<Row = Row>>(
        &mut self,
        surface: &mut S,
        position: &ChatScrollPosition,
    ) -> ViewportLanding {
        if let Some(row) = find_anchor(surface, &position.anchor_key, false) {
            return self.align(surface, row, position.anchor_top, None);
        }
        let metrics = scroll_metrics(surface);
        self.write(surface, position.scroll_top, &metrics, None, None)
    }

    /// Align with the physical floor, including fold room that newer content
    /// has not yet filled (`scrollToBottom`).
    ///
    /// The follow write itself is applied through the returned target: the
    /// caller's follow controller performs `to_bottom` and passes back the
    /// resulting metrics.
    pub fn scroll_to_bottom<S: ChatSurface>(
        &mut self,
        surface: &mut S,
        landed_metrics: ViewportMetrics,
    ) -> ViewportLanding {
        self.reclaim_below(surface);
        let landing = ViewportLanding {
            metrics: landed_metrics,
            position: None,
            turn: self.latest_turn(),
        };
        self.observation_top = landing.metrics.top;
        self.landing = Some(landing.clone());
        landing
    }

    /// Measure the rows a following reader's shrink keeps still before the
    /// first row of a commit closes at once (`measureClosing`).
    ///
    /// The geometry reads mirror the oracle exactly: rows above the closing
    /// rows keep painted positions; rows from the closing rows on are placed
    /// against the current content end.
    pub fn measure_closing<S: ChatSurface<Row = Row>>(
        &mut self,
        surface: &S,
        element: S::Row,
        follow_active: bool,
        follow_animating: bool,
        reader_pending: bool,
        paging_active: bool,
        motion: &dyn MotionState,
    ) {
        if self.closing.is_some() || !surface.row_connected(element) {
            return;
        }
        if !follow_active || follow_animating || reader_pending {
            return;
        }
        if paging_active || motion.fold_active() || motion.input_active() {
            return;
        }
        let scroll_height = surface.scroll_height();
        let height = surface.client_height();
        // The commit has not moved the scroll position, so it is the painted
        // one, within the follow threshold too.
        let painted = surface.scroll_top() + height;
        let origin = surface.scroller_rect().top - surface.scroll_top();
        let rows = surface.flow_rows();
        // End is the content end each row is placed against: painted for rows
        // above the closing rows.
        let end = |row: S::Row| -> f64 {
            if row != element
                && !surface.row_contains(row, element)
                && surface.row_precedes(row, element)
            {
                painted
            } else {
                scroll_height
            }
        };
        let screen = |row: S::Row, offset: f64| -> f64 { offset - origin - (end(row) - height) };
        let mut low = 0usize;
        let mut high = rows.len();
        while low < high {
            let middle = (low + high) / 2;
            let row = rows[middle];
            if screen(row, surface.row_rect(row).bottom) > 0.0 {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        let mut first: Option<usize> = None;
        for (index, row) in rows.iter().enumerate().skip(low) {
            let rect = surface.row_rect(*row);
            if screen(*row, rect.top) >= height {
                break;
            }
            if rect.height() > 0.0 && !surface.row_hidden(*row) {
                first = Some(index);
                break;
            }
        }
        let Some(first) = first else { return };
        let mut anchors: Vec<ShrinkAnchor<Row>> = Vec::new();
        // Rows are keyed by their index in this measurement; the adapter keeps
        // its own handles. See the note on `ShrinkAnchor<u64>` in mod.rs.
        let mut add = |row: S::Row, rect: Rect, anchors: &mut Vec<ShrinkAnchor<Row>>| {
            if rect.height() > 0.0 && !surface.row_hidden(row) {
                anchors.push(ShrinkAnchor {
                    element: row,
                    from_end: end(row) - (rect.top - origin),
                });
            }
        };
        let first_row = rows[first];
        let rect = surface.row_rect(first_row);
        add(first_row, rect, &mut anchors);
        // When the first visible row closes, the reader's eyes are on the rows
        // that follow it on screen.
        for row in rows.iter().copied().skip(first + 1) {
            let rect = surface.row_rect(row);
            if screen(row, rect.top) >= height {
                break;
            }
            add(row, rect, &mut anchors);
        }
        for row in rows.iter().copied().take(first).rev() {
            let rect = surface.row_rect(row);
            if screen(row, rect.bottom) <= -height {
                break;
            }
            add(row, rect, &mut anchors);
        }
        self.closing = Some(ClosingLayout {
            rows: anchors,
            content: scroll_height - surface.spacer_height(),
        });
        // The measurement lives until the frame's size observation consumes
        // it; the adapter clears `closing_live` after the second frame.
        self.closing_live = true;
    }

    /// Discard a closing measurement that survived its frame (adapter-driven,
    /// matching the oracle's double-rAF discard).
    pub fn discard_closing_frame(&mut self) {
        self.closing = None;
        self.closing_live = false;
    }
}

/// `setSpacer`: non-positive heights clear the reserved room.
pub fn write_spacer<S: ChatSurface>(surface: &mut S, height: f64) {
    surface.write_spacer(if height <= 0.0 { 0.0 } else { height.ceil() });
}

/// Resolve one anchor row by key (`anchor`): exact parts for reading anchors,
/// first visible part of the original Node for turn navigation.
pub fn find_anchor<S: ChatSurface>(surface: &S, key: &str, node_identity: bool) -> Option<S::Row> {
    let mut node_part: Option<S::Row> = None;
    for row in surface.anchor_rows() {
        if surface.row_anchor_key(row).as_deref() == Some(key)
            || (node_identity && surface.row_node_key(row).as_deref() == Some(key))
        {
            return Some(row);
        }
        if node_part.is_none() && surface.row_node_key(row).as_deref() == Some(key) {
            node_part = Some(row);
        }
    }
    node_part
}

/// Turns owning a set of anchor keys, for test assertions.
pub fn turns_of_items(items: &[ViewportTurnItem]) -> BTreeSet<i64> {
    items.iter().map(|item| item.turn).collect()
}
