//! Refresh-glyph turn state.

/// State of the CSS turn: while busy, then through the boundary of the turn already under way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RefreshGlyphState {
    pub busy: bool,
    pub turning: bool,
}

impl RefreshGlyphState {
    pub fn data_turning(&self) -> bool {
        self.busy || self.turning
    }

    pub fn animation_start(&mut self) {
        self.turning = true;
    }

    pub fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
    }

    pub fn animation_iteration(&mut self) {
        if !self.busy {
            self.turning = false;
        }
    }
}
