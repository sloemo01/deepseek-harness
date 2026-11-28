//! Reading-state, follow ownership, and history-navigation composition
//! (`use-chat-reading.ts`, `use-scroll-follow.ts`, `use-chat-navigation.ts`,
//! `use-chat-scroll.ts`).
//!
//! `u115a` owns the reusable toolkit-independent scroll primitives. This unit
//! supplies the oracle's composition rules and re-exports the primitives as the
//! public u115b surface.

pub use crate::units::u115a::scroll::{
    ChatNavigationState, ChatReading, ChatReadingState, ChatScrollPosition, FollowBehavior,
    HistoryAction, HistoryIntent, HistoryLoadStatus, JumpDecision, ReadingSample, ScrollCommand,
    ScrollFollow, TurnJump, TurnJumpLanding, TurnJumpPhase, ViewportMetrics,
    automatic_history_action,
};

/// Settled-position sampling interval in milliseconds.
pub const READING_SAMPLE_INTERVAL_MS: u64 = 500;

/// Follow tolerance passed by the original hook: source constant 24 plus one.
pub const SCROLL_FOLLOW_THRESHOLD: f64 = 25.0;

/// Input facts for one immutable content/layout pass.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChatScrollContentFacts {
    /// Node content, stream view, or scrollport identity changed since the prior pass.
    pub content_changed: bool,
    /// A pending initial layout exists, or following bottom requires one.
    pub initial_layout: bool,
    /// Initial node geometry is not measurable yet.
    pub initial_waiting: bool,
    /// Current growth came from the reader's own submitted input.
    pub own_input: bool,
    /// Bottom edge changed and can be attributed to that input.
    pub tip_changed: bool,
    /// At least one Chat node is loaded.
    pub has_loaded_content: bool,
    pub following_tail: bool,
    pub initialized: bool,
    pub active_turn: Option<u32>,
    pub bottom_turn: Option<u32>,
    pub reduced_motion: bool,
}

/// One owner-level content-scroll decision.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ChatScrollDecision {
    WaitForInitialLayout,
    OwnInputBottom(FollowBehavior),
    FollowTailBottom(FollowBehavior),
    /// Preserve the current semantic position across reflow/history prepend.
    RestorePosition,
    FollowActiveTurn {
        turn: u32,
        instant: bool,
    },
    None,
}

/// Compose the oracle's effect ordering into one deterministic decision.
pub fn decide_content_scroll(facts: ChatScrollContentFacts) -> ChatScrollDecision {
    if facts.content_changed {
        if facts.initial_layout {
            if facts.initial_waiting {
                return ChatScrollDecision::WaitForInitialLayout;
            }
            if facts.own_input
                && facts.tip_changed
                && facts.has_loaded_content
                && !facts.following_tail
            {
                return ChatScrollDecision::OwnInputBottom(FollowBehavior::Instant);
            }
            return ChatScrollDecision::FollowTailBottom(if facts.reduced_motion {
                FollowBehavior::Instant
            } else {
                FollowBehavior::Smooth
            });
        }
        if facts.own_input && facts.tip_changed && facts.has_loaded_content {
            let behavior = if facts.following_tail {
                FollowBehavior::Instant
            } else {
                FollowBehavior::Smooth
            };
            return ChatScrollDecision::OwnInputBottom(behavior);
        }
        if facts.following_tail {
            return ChatScrollDecision::FollowTailBottom(FollowBehavior::Instant);
        }
        return ChatScrollDecision::RestorePosition;
    }
    if facts.initialized && !facts.following_tail {
        if let Some(turn) = facts.active_turn {
            if Some(turn) != facts.bottom_turn {
                return ChatScrollDecision::FollowActiveTurn {
                    turn,
                    instant: facts.reduced_motion,
                };
            }
        }
    }
    ChatScrollDecision::None
}

/// Detect user-authored input from complete stream-view/message facts. Both
/// web oracle conditions are represented: an input-owning action at the stream
/// head, or a newly visible latest user echo after stream actions.
pub fn own_input_detected(
    last_stream_action_is_input: bool,
    last_stream_action_is_before_latest_user_echo: bool,
    prior_tip_changed: bool,
) -> bool {
    (last_stream_action_is_input || last_stream_action_is_before_latest_user_echo)
        && prior_tip_changed
}

/// History-edge decision combining manual/auto intent, current status, and errors.
pub fn history_action_for(
    following_tail: bool,
    edge_visible: bool,
    has_more: bool,
    status: HistoryLoadStatus,
    intent: HistoryIntent,
    manual_click: bool,
) -> HistoryAction {
    if manual_click {
        return if status == HistoryLoadStatus::Error {
            HistoryAction::LoadOlder
        } else {
            HistoryAction::Check
        };
    }
    if intent != HistoryIntent::Manual {
        return automatic_history_action(following_tail, edge_visible, has_more, status);
    }
    if !has_more {
        return HistoryAction::None;
    }
    match status {
        HistoryLoadStatus::Idle => HistoryAction::LoadOlder,
        HistoryLoadStatus::PendingConsumption => HistoryAction::Consume,
        HistoryLoadStatus::Loading | HistoryLoadStatus::Error => HistoryAction::None,
    }
}

/// Reader interaction behavior shared by wheel/touch/keyboard adapters.
pub fn reader_interaction(
    reading: &mut ChatReading,
    navigation: &mut ChatNavigationState,
    metrics: ViewportMetrics,
) -> ScrollCommand {
    reading.pause_following();
    navigation.reader_interacted();
    reading.follow.interrupt(metrics)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_input_wins_before_tail_follow() {
        let decision = decide_content_scroll(ChatScrollContentFacts {
            content_changed: true,
            initial_layout: false,
            own_input: true,
            tip_changed: true,
            has_loaded_content: true,
            following_tail: false,
            initialized: true,
            ..Default::default()
        });
        assert_eq!(
            decision,
            ChatScrollDecision::OwnInputBottom(FollowBehavior::Smooth)
        );
    }

    #[test]
    fn initial_layout_waits_for_measurable_nodes() {
        assert_eq!(
            decide_content_scroll(ChatScrollContentFacts {
                content_changed: true,
                initial_layout: true,
                initial_waiting: true,
                ..Default::default()
            }),
            ChatScrollDecision::WaitForInitialLayout
        );
    }

    #[test]
    fn manual_history_consumes_pending_page() {
        assert_eq!(
            history_action_for(
                false,
                false,
                true,
                HistoryLoadStatus::PendingConsumption,
                HistoryIntent::Manual,
                false,
            ),
            HistoryAction::Consume
        );
    }
}

/// Identity facts used by the committed-content effect in `use-chat-scroll.ts`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatScrollIdentity {
    pub is_open: bool,
    pub first_seq: Option<u64>,
    pub order_len: usize,
    pub last_key: Option<String>,
    pub last_is_user: bool,
    pub steering_id: Option<String>,
    pub submission_id: Option<String>,
    pub submission_steers: bool,
    pub running: bool,
}

/// Whether newly committed content is the reader's own input.
pub fn own_input(current: &ChatScrollIdentity, previous: Option<&ChatScrollIdentity>) -> bool {
    let steering_input = current.steering_id.is_some()
        && current.steering_id != previous.and_then(|value| value.steering_id.clone())
        && current.steering_id != previous.and_then(|value| value.submission_id.clone());
    let submission_input = current.submission_id.is_some()
        && current.submission_id != previous.and_then(|value| value.submission_id.clone())
        && current.submission_id != previous.and_then(|value| value.steering_id.clone());
    (current.last_is_user && current.last_key != previous.and_then(|value| value.last_key.clone()))
        || steering_input
        || submission_input
}

/// Whether steering owns an immediate landing rather than a smooth input reveal.
pub fn steering_input(current: &ChatScrollIdentity, previous: Option<&ChatScrollIdentity>) -> bool {
    let steering = current.steering_id.is_some()
        && current.steering_id != previous.and_then(|value| value.steering_id.clone())
        && current.steering_id != previous.and_then(|value| value.submission_id.clone());
    let submission = current.submission_id.is_some()
        && current.submission_id != previous.and_then(|value| value.submission_id.clone())
        && current.submission_id != previous.and_then(|value| value.steering_id.clone());
    steering || (submission && current.submission_steers)
}

/// Whether ordinary content growth can move the tail.
pub fn tip_changed(current: &ChatScrollIdentity, previous: Option<&ChatScrollIdentity>) -> bool {
    let Some(previous) = previous else {
        return true;
    };
    current.is_open != previous.is_open
        || current.first_seq != previous.first_seq
        || current.last_key != previous.last_key
        || current.order_len != previous.order_len
        || current.running != previous.running
        || current.steering_id != previous.steering_id
        || current.submission_id != previous.submission_id
}

/// Exact high-level content-commit branch selected before viewport/fold operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentCommitDecision {
    ClosedBeforeOpen,
    WaitForReaderSample,
    OpenRestore,
    OwnInput {
        use_fold: bool,
        behavior: FollowBehavior,
    },
    NavigationReconcile,
    FollowTail {
        use_fold: bool,
    },
    Reconcile,
}

/// Compose the oracle's committed-content branch ordering.
pub fn decide_content_commit(
    current: &ChatScrollIdentity,
    previous: Option<&ChatScrollIdentity>,
    was_opened: bool,
    reading_pending: bool,
    following_tail: bool,
    defer_completed_turns: bool,
    navigation_content_committed: bool,
    input_fold_available: bool,
) -> ContentCommitDecision {
    if !current.is_open && !was_opened {
        return ContentCommitDecision::ClosedBeforeOpen;
    }
    let own = own_input(current, previous);
    if reading_pending && !own {
        return ContentCommitDecision::WaitForReaderSample;
    }
    if current.is_open && !was_opened {
        return ContentCommitDecision::OpenRestore;
    }
    if own {
        let steering = steering_input(current, previous);
        return ContentCommitDecision::OwnInput {
            use_fold: defer_completed_turns && input_fold_available,
            behavior: if defer_completed_turns && !steering {
                FollowBehavior::Smooth
            } else {
                FollowBehavior::Instant
            },
        };
    }
    if navigation_content_committed {
        return ContentCommitDecision::NavigationReconcile;
    }
    if tip_changed(current, previous) && following_tail {
        return ContentCommitDecision::FollowTail {
            use_fold: defer_completed_turns && input_fold_available,
        };
    }
    ContentCommitDecision::Reconcile
}
