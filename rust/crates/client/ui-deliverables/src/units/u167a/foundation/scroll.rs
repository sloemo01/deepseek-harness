//! Bottom-follow intent and reader-position compensation for GPUI scrollports.

use gpui::{Pixels, ScrollHandle, point, px};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollPosition {
    /// Positive distance below the top.
    pub top: Pixels,
    /// Positive maximum distance below the top.
    pub bottom: Pixels,
}

impl From<&ScrollHandle> for ScrollPosition {
    fn from(handle: &ScrollHandle) -> Self {
        Self {
            top: -handle.offset().y,
            bottom: handle.max_offset().height,
        }
    }
}

pub struct ScrollFollow {
    following: bool,
    threshold: Pixels,
}

impl ScrollFollow {
    pub fn new(following: bool, threshold: Pixels) -> Self {
        Self {
            following,
            threshold: threshold.max(px(0.)),
        }
    }

    pub fn is_following(&self) -> bool {
        self.following
    }

    /// Call only for actual reader movement, not adjustment caused by a layout.
    pub fn reader_scrolled(&mut self, position: ScrollPosition) {
        self.following = position.bottom - position.top <= self.threshold;
    }

    pub fn follow_bottom(&mut self, handle: &ScrollHandle) {
        self.following = true;
        handle.scroll_to_bottom();
    }

    /// Compute the offset after growth, resize or prepend. Pass the movement of the
    /// same visible item's content-space top when known, otherwise zero.
    pub fn target(
        &self,
        before: ScrollPosition,
        new_bottom: Pixels,
        anchor_delta: Pixels,
    ) -> Pixels {
        let bottom = new_bottom.max(px(0.));
        if self.following {
            bottom
        } else {
            (before.top + anchor_delta).clamp(px(0.), bottom)
        }
    }

    /// Apply after the handle has measured the new scroll bounds.
    pub fn restore(&self, handle: &ScrollHandle, before: ScrollPosition, anchor_delta: Pixels) {
        let target = self.target(before, handle.max_offset().height, anchor_delta);
        handle.set_offset(point(handle.offset().x, -target));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn growth_follows_until_reader_scrolls_up_and_rearms_at_bottom() {
        let mut follow = ScrollFollow::new(true, px(6.));
        let bottom = ScrollPosition {
            top: px(100.),
            bottom: px(100.),
        };
        assert_eq!(follow.target(bottom, px(140.), px(0.)), px(140.));
        let reader = ScrollPosition {
            top: px(40.),
            bottom: px(140.),
        };
        follow.reader_scrolled(reader);
        assert!(!follow.is_following());
        assert_eq!(follow.target(reader, px(180.), px(0.)), px(40.));
        follow.reader_scrolled(ScrollPosition {
            top: px(175.),
            bottom: px(180.),
        });
        assert!(follow.is_following());
        assert_eq!(follow.target(reader, px(200.), px(0.)), px(200.));
    }

    #[test]
    fn preserving_an_item_accounts_for_content_changes_above_it() {
        let follow = ScrollFollow::new(false, px(0.));
        let before = ScrollPosition {
            top: px(35.),
            bottom: px(90.),
        };
        assert_eq!(follow.target(before, px(140.), px(50.)), px(85.));
        assert_eq!(follow.target(before, px(20.), px(0.)), px(20.));
        assert!(!follow.is_following());
    }
}
