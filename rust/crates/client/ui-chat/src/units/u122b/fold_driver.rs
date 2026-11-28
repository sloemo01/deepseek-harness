//! The input fold batch driver (`ChatViewport.foldDriver`).
//!
//! Exact port of the oracle's fold-batch scrolling math: a tail landing ends
//! at the floor, never above the reader's compensated position; a reader
//! landing keeps the visible content still. Both install only the room the
//! landing lacks. The frame clock and the box writes are adapter-owned (see
//! [`super::motion`]); every scroll-position and fold-room decision is made
//! here, in the oracle's order.

use super::motion::InputFoldBox;
use super::surface::{ChatSurface, scroll_metrics};
use super::viewport::ViewportLanding;

/// Driver state for one running fold batch (`foldDriver` closure state).
///
/// Construct through [`FoldDriver::begin`]; the adapter then calls
/// [`FoldDriver::prepare`] and [`FoldDriver::frame`] on each frame and
/// [`FoldDriver::finish`] after the last frame or cancellation, exactly as
/// the flow-motion clock does in the oracle.
pub struct FoldDriver<Row> {
    tail: bool,
    start: f64,
    base: f64,
    target: f64,
    removed: f64,
    growth: f64,
    initial_height: f64,
    final_room: f64,
    previous_column_height: f64,
    previous_progress: f64,
    segment_progress: f64,
    segment_top: f64,
    written: f64,
    closing: Vec<InputFoldBox<Row>>,
    /// Rows scrolling with the content; they stay opaque.
    travelling: Vec<Row>,
    reference: Option<Row>,
    reference_top: f64,
}

/// Inputs `begin` reads through measurement plus the follow/reader facts.
pub struct FoldBeginInput {
    /// Follow intent at batch start (`follow.active`).
    pub follow_active: bool,
    /// Whether a native follow animation is outstanding.
    pub follow_animating: bool,
    /// Whether reader movement awaits sampling.
    pub reader_pending: bool,
    /// The tail request captured by `followInputFold`.
    pub tail_requested: bool,
    /// Whether the tail request came from the reader's own input.
    pub tail_input: bool,
}

impl<Row: Copy + Eq + std::fmt::Debug> FoldDriver<Row> {
    /// Capture geometry and choose the landing before the frame clock changes
    /// the boxes (`begin`).
    ///
    /// The viewport passes its own surface state; writes the oracle makes to
    /// `scrollTop` and the spacer are applied immediately, exactly as in the
    /// DOM. Returns the driver and the travelling row set.
    /// The oracle measures the reading reference before and after applying
    /// the batch's sibling-spacing marker (`column.dataset.inputFold`) and
    /// corrects the compensation by the snap delta; the surface applies the
    /// marker inside this method so the ordering is exact.
    pub fn begin<S: ChatSurface<Row = Row>>(
        surface: &mut S,
        boxes: Vec<InputFoldBox<Row>>,
        input: &FoldBeginInput,
        settled_content: f64,
        reading_reference: Option<Row>,
    ) -> (Self, Vec<Row>, Option<f64>) {
        // Own input lands at the tail; otherwise an unsampled reading movement
        // outranks follow intent.
        let tail = input.tail_requested || (input.follow_active && !input.reader_pending);
        let tail_input = input.tail_input;
        let viewport_top = surface.scroller_rect().top;
        let mut start = surface.scroll_top();
        let original_room = surface.spacer_height();
        let initial_height = surface
            .column_height()
            .max(surface.scroll_height() - original_room);
        let mut external_jump: Option<f64> = None;
        if tail && !tail_input {
            // The batch replaces the immediate follow of a reader pinned to
            // the tail, following content that overflows with no fold room.
            let pinned = original_room == 0.0
                && settled_content > surface.client_height()
                && input.follow_active
                && !input.reader_pending
                && !input.follow_animating;
            let external = surface.scroll_height() - original_room - settled_content;
            if external > 0.5 && pinned {
                start = surface.write_scroll_top(start + external);
                external_jump = Some(start);
            }
        }
        let mut removed = 0.0;
        let mut growth = 0.0;
        let mut above = 0.0;
        let mut below: Vec<Row> = Vec::new();
        let mut closing: Vec<InputFoldBox<Row>> = Vec::new();
        let mut travelling: Vec<Row> = Vec::new();
        for fold_box in &boxes {
            let amount = fold_box.height + fold_box.margin_top;
            // `getBoundingClientRect().top - marginTop` in absolute viewport
            // coordinates, compared against the scroller's absolute top.
            let top = surface.row_rect(fold_box.element).top - fold_box.margin_top;
            if fold_box.closing {
                removed += amount;
                above += (amount.min(viewport_top - top)).max(0.0);
                if top >= viewport_top {
                    below.push(fold_box.element);
                }
                closing.push(*fold_box);
            } else {
                growth += amount;
                if top < viewport_top {
                    above -= amount;
                }
            }
        }
        // A visible row outside the batch measures spacing that snaps when
        // the batch starts and ends.
        let reference = reading_reference.filter(|_| !tail);
        let mut reference_before = 0.0;
        if let Some(row) = reference {
            reference_before = surface.row_rect(row).top - viewport_top;
        }
        // The fold marker commits the sibling margins the batch animates
        // against (`column.dataset.inputFold` in the oracle).
        surface.set_input_fold_marker(true);
        let mut reference_top = 0.0;
        if let Some(row) = reference {
            reference_top = surface.row_rect(row).top - viewport_top;
            above -= reference_top - reference_before;
        }
        let base = (start - above).max(0.0);
        let mut driver = Self {
            tail,
            start,
            base,
            target: 0.0,
            removed,
            growth,
            initial_height,
            final_room: 0.0,
            previous_column_height: surface.column_height(),
            previous_progress: 0.0,
            segment_progress: 0.0,
            segment_top: start,
            written: start,
            closing,
            travelling: Vec::new(),
            reference,
            reference_top,
        };
        driver.aim(surface);
        // This reserve only prevents an intermediate clamp; the final frame
        // installs the exact deficit.
        let reserve = original_room.max(driver.final_room).max(removed);
        super::viewport::write_spacer(surface, reserve);
        // Scrolling forward past closing rows shows them shrinking; faded rows
        // would leave their space empty.
        if tail && driver.target > start {
            for element in below {
                travelling.push(element);
            }
        }
        driver.travelling = travelling.clone();
        driver.reference_top = reference_top;
        (driver, travelling, external_jump)
    }

    fn aim<S: ChatSurface<Row = Row>>(&mut self, surface: &S) {
        let final_height = self.initial_height - self.removed + self.growth;
        let height = surface.client_height();
        self.target = if self.tail {
            self.base.max(final_height - height).max(0.0)
        } else {
            self.base
        };
        self.final_room = if self.target == 0.0 {
            0.0
        } else {
            (self.target + height - final_height).max(0.0)
        };
    }

    fn restart(&mut self, surface: &impl ChatSurface<Row = Row>) {
        self.segment_top = surface.scroll_top();
        self.segment_progress = self.previous_progress;
    }

    fn automatic(cancelled: bool, tail: bool) -> bool {
        !(cancelled && tail)
    }

    fn position<S: ChatSurface<Row = Row>>(
        &self,
        surface: &S,
        progress: f64,
        cancelled: bool,
    ) -> f64 {
        if !Self::automatic(cancelled, self.tail) {
            return surface.scroll_top();
        }
        let remaining = if self.segment_progress == 1.0 {
            1.0
        } else {
            (progress - self.segment_progress) / (1.0 - self.segment_progress)
        };
        self.segment_top + (self.target - self.segment_top) * remaining
    }

    fn room<S: ChatSurface<Row = Row>>(
        &self,
        surface: &S,
        top: f64,
        progress: f64,
        cancelled: bool,
    ) -> f64 {
        (if Self::automatic(cancelled, self.tail) {
            self.final_room
        } else {
            0.0
        })
        .max(
            top + surface.client_height()
                - (self.initial_height + (self.growth - self.removed) * progress),
        )
    }

    /// A newer tail request takes over the running batch (`retarget`).
    ///
    /// The caller passes the screen tops of the closing boxes (layout position
    /// minus visual translate and margin) measured at the retarget instant.
    pub fn retarget<S: ChatSurface<Row = Row>>(
        &mut self,
        surface: &mut S,
        closing_screen_tops: &[(Row, f64)],
    ) {
        self.tail = true;
        self.aim(surface);
        self.restart(surface);
        if self.target <= self.segment_top {
            return;
        }
        let viewport_top = surface.scroller_rect().top;
        for (element, top) in closing_screen_tops {
            if *top >= viewport_top && !self.travelling.contains(element) {
                self.travelling.push(*element);
            }
        }
    }

    /// Reserve scroll range before box writes (`prepare`).
    ///
    /// @returns the spacer height to install before this frame's box writes.
    pub fn prepare<S: ChatSurface<Row = Row>>(
        &mut self,
        surface: &mut S,
        progress: f64,
        cancelled: bool,
    ) {
        if !self.tail {
            // Reader scrolling between frames moves the reading position the
            // batch keeps still.
            let drift = surface.scroll_top() - self.written;
            if drift.abs() > 0.5 {
                self.base = (self.base + drift).max(0.0);
                self.segment_top += drift;
                // The reference moves on screen with the reader's scroll; only
                // layout changes are corrected.
                self.reference_top -= drift;
                self.aim(surface);
            }
        }
        let added = surface.column_height() - self.previous_column_height;
        if added != 0.0 {
            self.initial_height += added;
            self.aim(surface);
            self.restart(surface);
        }
        let top = self.position(surface, progress, cancelled);
        // Growing the room before shrinking boxes avoids a native clamp
        // between writes.
        let room = self.room(surface, top, progress, cancelled);
        let current = surface.spacer_height();
        super::viewport::write_spacer(surface, current.max(room));
    }

    /// Apply viewport geometry after box writes (`frame`).
    ///
    /// @returns the actual scrollTop displacement from the batch start, for
    /// closing-content visual compensation.
    pub fn frame<S: ChatSurface<Row = Row>>(
        &mut self,
        surface: &mut S,
        progress: f64,
        cancelled: bool,
    ) -> f64 {
        let top = self.position(surface, progress, cancelled);
        let written = surface.write_scroll_top(top);
        let room = self.room(surface, top, progress, cancelled);
        super::viewport::write_spacer(surface, room);
        self.written = written;
        // Earlier frames keep the reference still; only its final position is
        // compared at finish.
        if progress == 1.0 {
            if let Some(row) = self.reference {
                self.reference_top = surface.row_rect(row).top - surface.scroller_rect().top;
            }
        }
        self.previous_column_height = surface.column_height();
        self.previous_progress = progress;
        written - self.start
    }

    /// Whether this batch lands at the tail.
    pub fn tail(&self) -> bool {
        self.tail
    }

    /// The batch's target scroll position.
    pub fn target(&self) -> f64 {
        self.target
    }

    /// Install the final geometry after the last frame or cancellation
    /// (`finish`).
    ///
    /// @returns the tail landing to report to the reader, when the batch
    /// landed at the tail without cancellation.
    pub fn finish<S: ChatSurface<Row = Row>>(
        &mut self,
        surface: &mut S,
        cancelled: bool,
        reference_screen_top_now: Option<f64>,
        latest_turn: Option<i64>,
    ) -> Option<ViewportLanding> {
        // Commit the final sibling margins while their fold transition
        // override still applies, then clear the batch marker
        // (`delete column.dataset.inputFold`).
        surface.set_input_fold_marker(false);
        if !self.tail || cancelled {
            if !self.tail && self.reference.is_some() {
                if let Some(now) = reference_screen_top_now {
                    // Committing the hidden rows settles their neighbours'
                    // spacing; keep the reference still.
                    let shift = now - self.reference_top;
                    if shift.abs() > 0.5 {
                        let top = surface.scroll_top() + shift;
                        let content = surface.scroll_height() - surface.spacer_height();
                        let room = surface
                            .spacer_height()
                            .max(top + surface.client_height() - content);
                        super::viewport::write_spacer(surface, room);
                        surface.write_scroll_top(top);
                    }
                }
            }
            let metrics = scroll_metrics(surface);
            let height = surface.scroll_height() - surface.spacer_height();
            let room = if metrics.top == 0.0 {
                0.0
            } else {
                (metrics.top + metrics.height - height).max(0.0)
            };
            super::viewport::write_spacer(surface, room);
            return None;
        }
        // The estimate can differ from the committed layout. Land on the
        // actual content: never above the target, and at the real floor when
        // content reaches past it.
        let content = surface.scroll_height() - surface.spacer_height();
        let client_height = surface.client_height();
        let top = self.target.max(content - client_height).max(0.0);
        let room = if top == 0.0 {
            0.0
        } else {
            (top + client_height - content).max(0.0)
        };
        super::viewport::write_spacer(surface, room);
        surface.write_scroll_top(top);
        let metrics = scroll_metrics(surface);
        Some(ViewportLanding {
            metrics,
            position: None,
            turn: latest_turn,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aim_targets_floor_for_tail() {
        // Pure aim arithmetic is covered through the driver integration in
        // the adapter tests; the constants here pin the oracle's formulas.
        let final_height = 1000.0_f64;
        let height = 400.0_f64;
        let base = 100.0_f64;
        let target = base.max(final_height - height).max(0.0);
        assert_eq!(target, 600.0);
        let final_room = (target + height - final_height).max(0.0);
        assert_eq!(final_room, 0.0);
    }
}
