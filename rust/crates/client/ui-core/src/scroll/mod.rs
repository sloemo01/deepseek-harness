//! Toolkit-independent scroll ownership for the native transcript.
//!
//! GPUI scroll handles deliver offsets rather than DOM `scroll`/`scrollend`
//! events, but the externally visible policy is unchanged: reader movement can
//! take ownership from bottom-follow, native follow animation progress is not
//! reader movement, semantic positions survive history prepends, and explicit
//! turn navigation supersedes pending sampling.

/// Scroll position, caller-supplied floor, and viewport height.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewportMetrics {
    pub top: f64,
    pub floor: f64,
    pub height: f64,
}

impl ViewportMetrics {
    pub fn new(top: f64, height: f64, content_height: f64) -> Self {
        Self {
            top,
            height,
            floor: (content_height - height).max(0.0),
        }
    }
}

/// Native command the platform adapter must apply to its scroll handle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScrollCommand {
    None,
    Jump { top: f64 },
    Smooth { top: f64 },
    RetargetSmooth { top: f64 },
    Interrupt { top: f64 },
}

/// One scrollport's follow intent; native animation progress does not count as reader movement.
#[derive(Clone, Debug)]
pub struct ScrollFollow {
    following: bool,
    threshold: f64,
    target: Option<f64>,
    sampled_top: Option<f64>,
}

impl ScrollFollow {
    pub fn new(following: bool, threshold: f64) -> Self {
        Self {
            following,
            threshold,
            target: None,
            sampled_top: None,
        }
    }

    /// Expose follow intent independently of the current offset.
    pub fn active(&self) -> bool {
        self.following
    }

    /// Expose outstanding native motion before accepting reader input.
    pub fn animating(&self) -> bool {
        self.target.is_some()
    }

    /// Classify bottom arrivals using this scrollport's own tolerance.
    pub fn near_bottom(&self, metrics: ViewportMetrics) -> bool {
        (metrics.floor - metrics.top).abs() <= self.threshold
    }

    /// Commit caller-owned follow decisions without moving the scrollport.
    pub fn set_following(&mut self, active: bool) {
        self.following = active;
        if !active {
            self.target = None;
        }
    }

    /// Adopt the next visible layout as a fresh reader position.
    pub fn reset(&mut self) {
        self.set_following(false);
        self.sampled_top = None;
    }

    /// Adopt delivered scrolling while retaining intent during native animation.
    pub fn sample(&mut self, metrics: ViewportMetrics, moved_by_reader: Option<bool>) -> bool {
        let moved = moved_by_reader.unwrap_or_else(|| {
            self.sampled_top
                .is_none_or(|top| (metrics.top - top).abs() > 0.5)
        });
        self.sampled_top = Some(metrics.top);
        if !self.animating() && moved {
            self.following = self.near_bottom(metrics);
        }
        self.active()
    }

    /// Settle native scrolling; an off-target stop releases follow intent.
    pub fn settle(&mut self, metrics: ViewportMetrics) -> bool {
        let target = self.target.take();
        self.sample(
            metrics,
            target.map(|target| (metrics.top - target.min(metrics.floor)).abs() > self.threshold),
        )
    }

    /// Position immediately and adopt the resulting follow intent.
    pub fn jump(&mut self, metrics: ViewportMetrics, top: f64) -> (ViewportMetrics, ScrollCommand) {
        let animated = self.animating();
        self.target = None;
        let target = top.clamp(0.0, metrics.floor);
        let command = if animated || target != metrics.top {
            ScrollCommand::Jump { top: target }
        } else {
            ScrollCommand::None
        };
        let landed = ViewportMetrics {
            top: target,
            ..metrics
        };
        self.sampled_top = Some(target);
        self.following = self.near_bottom(landed);
        (landed, command)
    }

    /// Follow the measured floor. Smooth requests preserve an outstanding target;
    /// immediate growth retargets active motion rather than cutting to the floor.
    pub fn to_bottom(
        &mut self,
        metrics: ViewportMetrics,
        behavior: FollowBehavior,
        reduced_motion: bool,
    ) -> ScrollCommand {
        self.following = true;
        if metrics.top == metrics.floor {
            return self.jump(metrics, metrics.floor).1;
        }
        if behavior == FollowBehavior::Instant && self.animating() {
            if self.target != Some(metrics.floor) {
                self.target = Some(metrics.floor);
                return ScrollCommand::RetargetSmooth { top: metrics.floor };
            }
            return ScrollCommand::None;
        }
        if behavior == FollowBehavior::Instant || (!self.animating() && self.near_bottom(metrics)) {
            return self.jump(metrics, metrics.floor).1;
        }
        if reduced_motion {
            return self.jump(metrics, metrics.floor).1;
        }
        if self.target.is_none() {
            self.target = Some(metrics.floor);
            return ScrollCommand::Smooth { top: metrics.floor };
        }
        ScrollCommand::None
    }

    /// Cancel native motion before a reader gesture; only subsequent actual
    /// movement changes follow intent.
    pub fn interrupt(&mut self, metrics: ViewportMetrics) -> ScrollCommand {
        if !self.animating() {
            return ScrollCommand::None;
        }
        self.target = None;
        self.sampled_top = Some(metrics.top);
        ScrollCommand::Interrupt { top: metrics.top }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FollowBehavior {
    Instant,
    Smooth,
}

/// In-memory reader position resilient to transcript reflow.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatScrollPosition {
    pub anchor_key: String,
    pub anchor_top: f64,
    pub scroll_top: f64,
}

/// Reading facts that affect Chat chrome and initial rail placement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChatReadingState {
    pub initialized: bool,
    pub following_tail: bool,
    pub active_turn: Option<u32>,
}

/// Settled reader position delivered to history-navigation policy.
#[derive(Clone, Debug, PartialEq)]
pub struct ReadingSample {
    pub position: Option<ChatScrollPosition>,
    pub moved_by_reader: bool,
    pub following_tail: bool,
}

/// Pure reading-policy transition applied after a platform adapter lands or samples scroll geometry.
#[derive(Clone, Debug)]
pub struct ChatReading {
    pub state: ChatReadingState,
    pub follow: ScrollFollow,
    pending: bool,
}

impl ChatReading {
    pub const FOLLOW_THRESHOLD: f64 = 25.0;

    pub fn new(saved_position: Option<&ChatScrollPosition>, initial_turn: Option<u32>) -> Self {
        let following_tail = saved_position.is_none();
        Self {
            state: ChatReadingState {
                initialized: false,
                following_tail,
                active_turn: initial_turn,
            },
            follow: ScrollFollow::new(following_tail, Self::FOLLOW_THRESHOLD),
            pending: false,
        }
    }

    pub fn pending(&self) -> bool {
        self.pending
    }

    /// Release bottom follow and pending sampling for an explicit navigation.
    pub fn pause_following(&mut self) {
        self.pending = false;
        self.state.following_tail = false;
        self.follow.set_following(false);
    }

    /// Commit a bottom landing and clear saved reader position.
    pub fn landed_at_tail(&mut self, latest_turn: Option<u32>) {
        self.pending = false;
        self.follow.set_following(true);
        self.state = ChatReadingState {
            initialized: true,
            following_tail: true,
            active_turn: latest_turn,
        };
    }

    /// Adopt a known navigation landing without rediscovering its anchor.
    pub fn accept_navigation(
        &mut self,
        metrics: ViewportMetrics,
        turn: Option<u32>,
        latest_turn: Option<u32>,
    ) -> bool {
        self.pending = false;
        let following = self.follow.near_bottom(metrics);
        self.follow.set_following(following);
        self.state = ChatReadingState {
            initialized: true,
            following_tail: following,
            active_turn: turn.or(if following {
                latest_turn
            } else {
                self.state.active_turn
            }),
        };
        following
    }

    /// Reader input marks sampling pending; arrivals within one pixel of the floor
    /// take bottom ownership immediately, as in the web scroll handler.
    pub fn on_scroll(&mut self, metrics: ViewportMetrics, moved_by_reader: bool) -> bool {
        if self.follow.animating() {
            return false;
        }
        if (!moved_by_reader && self.state.following_tail)
            || (moved_by_reader && (metrics.top - metrics.floor).abs() < 1.0)
        {
            self.follow.set_following(true);
            self.state.following_tail = true;
            return true;
        }
        self.pending = true;
        false
    }

    /// Settle pending reader movement. The adapter supplies a semantic position
    /// when the reader is not following the tail.
    pub fn flush_sample(
        &mut self,
        metrics: ViewportMetrics,
        moved_by_reader: bool,
        capture_position: impl FnOnce() -> Option<ChatScrollPosition>,
        latest_turn: Option<u32>,
        visible_turn: impl FnOnce(ViewportMetrics) -> Option<u32>,
    ) -> ReadingSample {
        self.pending = false;
        let following_tail = self.follow.sample(metrics, Some(moved_by_reader));
        let mut position = None;
        if !following_tail {
            position = capture_position();
            self.follow.set_following(false);
        }
        let active_turn = if self.follow.near_bottom(metrics) {
            latest_turn
        } else {
            visible_turn(metrics)
        };
        self.state = ChatReadingState {
            initialized: true,
            following_tail,
            active_turn,
        };
        ReadingSample {
            position,
            moved_by_reader,
            following_tail,
        }
    }

    /// Reconcile a layout change without overriding unsampled reader input.
    pub fn on_resize(&mut self, latest_turn: Option<u32>) -> bool {
        if self.pending {
            return false;
        }
        if self.state.following_tail {
            self.state.active_turn = latest_turn;
            return true;
        }
        false
    }
}

/// History availability and loading operations for the committed Chat window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryLoadStatus {
    Idle,
    Loading,
    PendingConsumption,
    Error,
}

/// History/turn-rail state for one navigation owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatNavigationState {
    pub busy_turn: Option<u32>,
    pub intent: HistoryIntent,
    pub jump: Option<TurnJump>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryIntent {
    None,
    Auto,
    Manual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnJump {
    pub turn: u32,
    pub seq: u64,
    pub phase: TurnJumpPhase,
    pub landing: TurnJumpLanding,
    pub repage_head: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnJumpPhase {
    Loading,
    Settled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnJumpLanding {
    Pending,
    Landed,
    Interrupted,
}

/// Pure navigation decisions. The GPUI/shell adapter performs `load_through`,
/// `consume_older`, and actual scroll landings; stale-completion exclusion is
/// represented by replacing or cancelling this state.
impl ChatNavigationState {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Selecting an unloaded turn starts a replaceable jump and its busy indicator.
    pub fn navigate_to_unloaded(&mut self, turn: u32, seq: u64) {
        *self = Self {
            busy_turn: Some(turn),
            intent: HistoryIntent::None,
            jump: Some(TurnJump {
                turn,
                seq,
                phase: TurnJumpPhase::Loading,
                landing: TurnJumpLanding::Pending,
                repage_head: None,
            }),
        };
    }

    /// Reader interaction releases the jump and busy indicator but does not
    /// cancel an accepted history click.
    pub fn reader_interacted(&mut self) {
        if let Some(mut jump) = self.jump {
            jump.landing = TurnJumpLanding::Interrupted;
            self.jump = Some(jump);
        }
        self.busy_turn = None;
    }

    pub fn cancel(&mut self) {
        self.intent = HistoryIntent::None;
        self.jump = None;
        self.busy_turn = None;
    }

    /// Request and consume one page, retaining the click until success,
    /// exhaustion, or failure.
    pub fn load_earlier(&mut self, history_error: bool) -> HistoryAction {
        self.cancel();
        self.intent = HistoryIntent::Manual;
        if history_error {
            HistoryAction::LoadOlder
        } else {
            HistoryAction::Check
        }
    }

    /// A load-through promise settles; stale callers cannot revive a cancelled jump.
    pub fn settle_jump(&mut self, turn: u32) {
        if self.jump.is_some_and(|jump| jump.turn == turn)
            && let Some(mut jump) = self.jump
        {
            jump.phase = TurnJumpPhase::Settled;
            self.jump = Some(jump);
        }
    }

    /// Decide whether another page is required after history commits.
    pub fn reconcile_jump(&mut self, first_seq: Option<u64>, has_more: bool) -> JumpDecision {
        let Some(mut jump) = self.jump else {
            return JumpDecision::None;
        };
        if jump.phase == TurnJumpPhase::Loading {
            return JumpDecision::Wait;
        }
        let uncovered = first_seq.is_none_or(|first| first > jump.seq);
        if uncovered && has_more && jump.repage_head != first_seq {
            jump.repage_head = first_seq;
            jump.phase = TurnJumpPhase::Loading;
            self.jump = Some(jump);
            return JumpDecision::LoadThrough(jump.seq);
        }
        JumpDecision::LandOrFallback(jump.turn)
    }
}

impl Default for ChatNavigationState {
    fn default() -> Self {
        Self {
            busy_turn: None,
            intent: HistoryIntent::None,
            jump: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryAction {
    None,
    Check,
    LoadOlder,
    Consume,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JumpDecision {
    None,
    Wait,
    LoadThrough(u64),
    LandOrFallback(u32),
}

/// Automatic edge policy: never consume while the bottom-follower owns the tail.
pub fn automatic_history_action(
    following_tail: bool,
    edge_visible: bool,
    has_more: bool,
    status: HistoryLoadStatus,
) -> HistoryAction {
    if following_tail || !edge_visible || !has_more {
        return HistoryAction::None;
    }
    match status {
        HistoryLoadStatus::Idle => HistoryAction::LoadOlder,
        HistoryLoadStatus::PendingConsumption => HistoryAction::Consume,
        HistoryLoadStatus::Loading | HistoryLoadStatus::Error => HistoryAction::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smooth_follow_retargets_instead_of_cutting_to_the_floor() {
        let mut follow = ScrollFollow::new(true, 25.0);
        let initial = ViewportMetrics {
            top: 0.0,
            floor: 500.0,
            height: 100.0,
        };
        assert_eq!(
            follow.to_bottom(initial, FollowBehavior::Smooth, false),
            ScrollCommand::Smooth { top: 500.0 }
        );
        let grown = ViewportMetrics {
            floor: 700.0,
            ..initial
        };
        assert_eq!(
            follow.to_bottom(grown, FollowBehavior::Instant, false),
            ScrollCommand::RetargetSmooth { top: 700.0 }
        );
        assert!(follow.animating());
    }

    #[test]
    fn reader_movement_releases_and_bottom_arrival_reacquires_follow() {
        let mut follow = ScrollFollow::new(true, 25.0);
        let away = ViewportMetrics {
            top: 100.0,
            floor: 500.0,
            height: 100.0,
        };
        assert!(!follow.sample(away, Some(true)));
        assert!(!follow.active());
        let bottom = ViewportMetrics { top: 490.0, ..away };
        assert!(follow.sample(bottom, Some(true)));
        assert!(follow.active());
    }

    #[test]
    fn unloaded_turn_jump_repages_until_window_covers_the_sequence() {
        let mut nav = ChatNavigationState::default();
        nav.navigate_to_unloaded(8, 400);
        nav.settle_jump(8);
        assert_eq!(
            nav.reconcile_jump(Some(500), true),
            JumpDecision::LoadThrough(400)
        );
        nav.settle_jump(8);
        assert_eq!(
            nav.reconcile_jump(Some(350), true),
            JumpDecision::LandOrFallback(8)
        );
    }

    #[test]
    fn automatic_history_never_loads_while_following_tail() {
        assert_eq!(
            automatic_history_action(true, true, true, HistoryLoadStatus::Idle),
            HistoryAction::None
        );
        assert_eq!(
            automatic_history_action(false, true, true, HistoryLoadStatus::Idle),
            HistoryAction::LoadOlder
        );
    }
}


/// Scalar bottom-follow/anchor-restoration policy shared by toolkit scroll adapters.
///
/// Unlike [`ScrollFollow`], which owns animated transcript navigation commands,
/// this policy is a pure offset calculation for adapters that measure growth,
/// resize, or prepends after their toolkit has produced new scroll bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnchorScrollFollow {
    following: bool,
    threshold: f64,
}

impl AnchorScrollFollow {
    pub fn new(following: bool, threshold: f64) -> Self {
        Self {
            following,
            threshold: threshold.max(0.0),
        }
    }

    pub fn is_following(&self) -> bool {
        self.following
    }

    /// Call only for actual reader movement, not adjustment caused by a layout.
    pub fn reader_scrolled(&mut self, top: f64, bottom: f64) {
        self.following = bottom - top <= self.threshold;
    }

    pub fn follow_bottom(&mut self) {
        self.following = true;
    }

    /// Compute the offset after growth, resize or prepend. Pass the movement of the
    /// same visible item's content-space top when known, otherwise zero.
    pub fn target(&self, before_top: f64, new_bottom: f64, anchor_delta: f64) -> f64 {
        let bottom = new_bottom.max(0.0);
        if self.following {
            bottom
        } else {
            (before_top + anchor_delta).clamp(0.0, bottom)
        }
    }
}

#[cfg(test)]
mod anchor_tests {
    use super::*;

    #[test]
    fn growth_follows_until_reader_scrolls_up_and_rearms_at_bottom() {
        let mut follow = AnchorScrollFollow::new(true, 6.0);
        assert_eq!(follow.target(100.0, 140.0, 0.0), 140.0);
        follow.reader_scrolled(40.0, 140.0);
        assert!(!follow.is_following());
        assert_eq!(follow.target(40.0, 180.0, 0.0), 40.0);
        follow.reader_scrolled(175.0, 180.0);
        assert!(follow.is_following());
        assert_eq!(follow.target(40.0, 200.0, 0.0), 200.0);
    }

    #[test]
    fn preserving_an_item_accounts_for_content_changes_above_it() {
        let follow = AnchorScrollFollow::new(false, 0.0);
        assert_eq!(follow.target(35.0, 140.0, 50.0), 85.0);
        assert_eq!(follow.target(35.0, 20.0, 0.0), 20.0);
        assert!(!follow.is_following());
    }
}
