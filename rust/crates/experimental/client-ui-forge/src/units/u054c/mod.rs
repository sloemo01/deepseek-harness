//! Migration unit `u054c`: `ChangesTab.tsx` as a platform-neutral model plus GPUI adapter.

pub mod model;
pub mod view;

pub use model::{
    ChangesData, ChangesReads, Expansion, ExpansionText, FileExpansionState, LARGE_FILE_LINES,
    OPEN_LINES, RemoteFailure, RemoteResult, ReviewQueueError, ScopeChoice, SourceKind,
    ThreadCenter, Translate, ViewedMarks, ViewedState, Wanted, WriteRefusal, badge_of,
    base_failure_of, base_ref_of, commits_of, failure_key, file_actions, file_index,
    host_viewed_from_read, initially_open, path_tooltip_of, read_changes, renamed_from,
    review_source_of, scope_kind, shown_by, viewed_source_of, viewed_state_of, write_refusal_of,
};
pub use view::{
    ChangesNativeView, ChangesUiAction, ChangesViewInput, FileTreePosition, ViewBodyState,
    translate,
};
