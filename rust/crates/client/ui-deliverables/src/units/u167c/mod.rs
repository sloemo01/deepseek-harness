//! Migration unit `u167c`: the turn-scoped deliverables projection and the
//! per-tab review viewing state, ported from the TypeScript oracle files
//! `client/turn-deliverables.ts` and `client/review-store.ts`.
//!
//! Both ports are platform-neutral logic: the projection is a pure state
//! machine over session events and the review state is a keyed store bucket
//! API. Wire validation primitives (`is_changes_event`, `is_presented_data`,
//! workspace-path semantics) are shared with the sibling unit through
//! `u167a::wire`, whose own scope — the package-root `changes.ts` and
//! `presented.ts` — owns those definitions.

pub mod review_store;
pub mod turn_deliverables;

pub use review_store::{ReviewState, ReviewTabState, navigated_index};
pub use turn_deliverables::{
    ChangesTurnData, DeliverablesState, DeliverablesTurnData, MentionResolution, PresentedPath,
    ProducedPath, changes_for_closing, mention_target, presented_for_closing, produced_for_closing,
    resolve_file_mention, select_produced_files,
};
