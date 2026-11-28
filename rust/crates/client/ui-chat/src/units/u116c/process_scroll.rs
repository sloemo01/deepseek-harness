//! Capped process-group scrolling policy (`chat/use-process-scroll.ts`).
//!
//! GPUI adapters own DOM-like resize/scroll delivery. This state machine keeps
//! the exact externally visible policy: one-shot initial placement, independent
//! bottom-follow, reader gesture interruption, and edge fades.

use crate::units::u115a::scroll::{FollowBehavior, ScrollCommand, ScrollFollow, ViewportMetrics};

/// Edge-fade state of the capped scrolling body.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScrollEdges {
    pub can_scroll_up: bool,
    pub can_scroll_down: bool,
}

const AT_REST: ScrollEdges = ScrollEdges {
    can_scroll_up: false,
    can_scroll_down: false,
};

/// Initial position requested while a group is manually opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitialProcessPosition {
    Top,
    Bottom,
}

/// Causes distinguished by the web hook's resize, scroll, and scrollend paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessScrollCause {
    Resize,
    Scroll,
    ScrollEnd,
}

/// Result of synchronizing measured scroll state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProcessScrollUpdate {
    pub edges: ScrollEdges,
    pub command: ScrollCommand,
}

/// Independent process-group follow controller.
#[derive(Clone, Debug)]
pub struct ProcessScroll {
    follow: ScrollFollow,
    initial_position: Option<InitialProcessPosition>,
    edges: ScrollEdges,
    open: bool,
    grouped: bool,
}

impl Default for ProcessScroll {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessScroll {
    /// The React hook constructs `useScrollFollow(false, 1)`.
    pub fn new() -> Self {
        Self {
            follow: ScrollFollow::new(false, 1.0),
            initial_position: None,
            edges: AT_REST,
            open: false,
            grouped: true,
        }
    }

    pub fn edges(&self) -> ScrollEdges {
        self.edges
    }

    /// Queue one-shot positioning used when a collapsed process opens.
    pub fn initialize(&mut self, position: InitialProcessPosition) {
        self.initial_position = Some(position);
    }

    /// Mirror the hook's grouped/open layout effect: interrupt active motion,
    /// adopt a fresh layout, and discard a pending initial jump when uncapped.
    pub fn set_open_grouped(
        &mut self,
        open: bool,
        grouped: bool,
        metrics: ViewportMetrics,
    ) -> ScrollCommand {
        self.open = open;
        self.grouped = grouped;
        let command = self.interrupt(metrics);
        self.follow.reset();
        if !grouped || !open {
            self.initial_position = None;
        }
        command
    }

    /// Interrupt active animation for wheel, touchstart, pointerdown, and
    /// unprevented scrolling keys, including gestures from editable controls.
    pub fn interrupt(&mut self, metrics: ViewportMetrics) -> ScrollCommand {
        self.follow.interrupt(metrics)
    }

    /// Whether a keyboard key belongs to the source's interruption set.
    pub fn is_scroll_key(key: &str) -> bool {
        matches!(
            key,
            "ArrowUp" | "ArrowDown" | "PageUp" | "PageDown" | "Home" | "End" | " "
        )
    }

    /// Handle a keydown after the platform reports default-prevention state.
    pub fn key_interrupt(
        &mut self,
        key: &str,
        default_prevented: bool,
        metrics: ViewportMetrics,
    ) -> ScrollCommand {
        if !default_prevented && Self::is_scroll_key(key) {
            self.interrupt(metrics)
        } else {
            ScrollCommand::None
        }
    }

    /// Synchronize one resize/scroll/scrollend sample. `capped` corresponds to
    /// the body not being inside `[hidden]` or `[data-group-expanded-mode]`.
    pub fn sync(
        &mut self,
        cause: ProcessScrollCause,
        mut metrics: ViewportMetrics,
        capped: bool,
    ) -> ProcessScrollUpdate {
        if !capped {
            self.follow.reset();
            self.edges = AT_REST;
            return ProcessScrollUpdate {
                edges: self.edges,
                command: ScrollCommand::None,
            };
        }

        let mut command = ScrollCommand::None;
        let initial = (cause == ProcessScrollCause::Resize)
            .then_some(self.initial_position)
            .flatten();
        if let Some(initial) = initial {
            let target = if initial == InitialProcessPosition::Bottom {
                metrics.floor
            } else {
                0.0
            };
            let (landed, jump) = self.follow.jump(metrics, target);
            metrics = landed;
            command = jump;
            if initial == InitialProcessPosition::Top {
                self.follow.set_following(false);
            }
            self.initial_position = None;
        } else {
            let was_animating = self.follow.animating();
            if cause == ProcessScrollCause::ScrollEnd {
                self.follow.settle(metrics);
            } else {
                self.follow.sample(metrics, None);
            }
            if self.follow.active()
                && (cause == ProcessScrollCause::Resize
                    || (cause == ProcessScrollCause::ScrollEnd && was_animating))
            {
                command = self
                    .follow
                    .to_bottom(metrics, FollowBehavior::Smooth, false);
                if let ScrollCommand::Jump { top }
                | ScrollCommand::Smooth { top }
                | ScrollCommand::RetargetSmooth { top } = command
                {
                    metrics.top = top.min(metrics.floor);
                }
            }
        }
        let next = ScrollEdges {
            can_scroll_up: metrics.top > 1.0,
            can_scroll_down: metrics.top < metrics.floor - 1.0,
        };
        if self.edges != next {
            self.edges = next;
        }
        ProcessScrollUpdate {
            edges: self.edges,
            command,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics(top: f64) -> ViewportMetrics {
        ViewportMetrics::new(top, 100.0, 300.0)
    }

    #[test]
    fn initial_bottom_is_consumed_by_resize() {
        let mut scroll = ProcessScroll::new();
        scroll.initialize(InitialProcessPosition::Bottom);
        let update = scroll.sync(ProcessScrollCause::Resize, metrics(0.0), true);
        assert_eq!(update.command, ScrollCommand::Jump { top: 200.0 });
        assert!(update.edges.can_scroll_up);
        assert!(!update.edges.can_scroll_down);
        let second = scroll.sync(ProcessScrollCause::Resize, metrics(200.0), true);
        assert_eq!(second.command, ScrollCommand::None);
    }

    #[test]
    fn uncapped_body_resets_edges_and_initial_position() {
        let mut scroll = ProcessScroll::new();
        scroll.initialize(InitialProcessPosition::Top);
        let update = scroll.sync(ProcessScrollCause::Resize, metrics(50.0), false);
        assert_eq!(update.edges, AT_REST);
        assert!(scroll.initial_position.is_none());
    }

    #[test]
    fn scroll_keys_match_source_set() {
        for key in [
            "ArrowUp",
            "ArrowDown",
            "PageUp",
            "PageDown",
            "Home",
            "End",
            " ",
        ] {
            assert!(ProcessScroll::is_scroll_key(key));
        }
        assert!(!ProcessScroll::is_scroll_key("Enter"));
    }
}
