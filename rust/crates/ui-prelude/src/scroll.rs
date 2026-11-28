//! GPUI scroll-handle adapter over the neutral bottom-follow policy.

use dsh_client_ui_core::scroll::AnchorScrollFollow;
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
    core: AnchorScrollFollow,
}

impl ScrollFollow {
    pub fn new(following: bool, threshold: Pixels) -> Self {
        Self {
            core: AnchorScrollFollow::new(following, f64::from(threshold.max(px(0.)))),
        }
    }

    pub fn is_following(&self) -> bool {
        self.core.is_following()
    }

    /// Call only for actual reader movement, not adjustment caused by a layout.
    pub fn reader_scrolled(&mut self, position: ScrollPosition) {
        self.core
            .reader_scrolled(f64::from(position.top), f64::from(position.bottom));
    }

    pub fn follow_bottom(&mut self, handle: &ScrollHandle) {
        self.core.follow_bottom();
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
        px(self.core.target(
            f64::from(before.top),
            f64::from(new_bottom),
            f64::from(anchor_delta),
        ) as f32)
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
    fn adapter_preserves_neutral_anchor_math() {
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
}
