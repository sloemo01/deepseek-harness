//! `u122c` — incremental keyed Chat snapshot builder.
//!
//! Native port of `packages/client/ui-chat/src/client/conversation-nodes/chat-snapshot-builder.ts`
//! plus the small helper modules its logic reads (`group-tree-segments.ts`,
//! `turn-navigation.ts`, `turn-process-presentation.ts`, the recall/skill
//! readers of `event-projection.ts`, and the contract types of
//! `contract/chat-nodes.ts`, `contract/chat-visibility.ts`,
//! `contract/group-tree.ts`, `contract/snapshot.ts`).
//!
//! Cross-lane facades (documented in `model.rs`):
//!
//! - `ChatLocation` / `ChatTimelineSnapshot` narrow the conversation engine's
//!   location and timeline types to the facts this builder reads. Once the
//!   conversation-engine lane lands, replace them by conversion.
//! - Node payloads stay `serde_json::Value`; the node-definition units own the
//!   typed payload shapes. The builder logic reads exactly the fields the
//!   TypeScript oracle reads.
//! - `registerChatConversationView` / `ConversationViewBuilder` registration
//!   glue belongs to the conversation-view registry lane; this unit exposes
//!   [`ChatSnapshotBuilder`] with the same `replace`/`apply`/`publish`/
//!   `groupInput` semantics.

pub mod builder;
pub mod legacy;
pub mod model;
pub mod navigation;
pub mod ordering;
pub mod process;
pub mod projectors;
pub mod segments;
pub mod store;

pub use builder::{ChatApplyInput, ChatNodeChange, ChatReplaceInput, ChatSnapshotBuilder};
pub use legacy::{LegacyConversationSlice, LegacyPartial, LegacySliceBuilder, LegacyTurnTiming};
pub use model::{
    ChatBoundaryEvent, ChatConversationViewNode, ChatGroupTree, ChatLocation, ChatLocationStatus,
    ChatTimelineSnapshot, ChatTimelineTurn, ChatTurnEnd, ChatTurnLocation, ChatVisibility,
    is_at_or_outside, location_identity, session_recall_labels, skill_invocation_name,
};
pub use navigation::{MutableTurnNavigationIndex, TurnNavigationItem, turn_navigation_item};
pub use ordering::{
    PresentationPosition, TurnOrderingPresentation, ordered_visible_chat_nodes,
    presentation_position, turn_ordering_presentations,
};
pub use process::{ChatTurnProcessPresentation, ChatTurnProcessProjector, derive_presentation};
pub use projectors::{ReferenceLabelProjector, SkillNameProjector, slash_entry_of};
pub use segments::GroupTreeSegments;
pub use store::{
    ChatBoolSource, ChatNodeProcessSource, ChatNodeSource, ChatNodeStore, ChatTurnDataSource,
    GroupNodePosition, MutableChatLocationIndex, NodeLookup,
};
