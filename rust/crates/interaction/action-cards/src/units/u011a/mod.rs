//! Migration unit `u011a`: the action-cards host service of
//! `packages/interaction/action-cards` — fence scanning, Session projection
//! folding, shared types and the kind registry with user-action checks.

pub mod fence;
pub mod projection;
pub mod service;
pub mod types;

pub use fence::action_card_fences;
pub use projection::{ActionCardState, CardContentBlock, CardSessionEvent, apply, fold};
pub use service::{
    ActionCardKind, ActionCards, CardAgent, FiberSnapshot, is_plugin_stopping, status_notice,
};
pub use types::{
    ACTION_CARD_FENCE_LANGUAGE, ActionCardDecision, ActionCardFields, ActionCardId,
    ActionCardProposal, ActionCardResult, ActionCardVerb, ActionCardView, DISMISS, OrderedMap,
};
