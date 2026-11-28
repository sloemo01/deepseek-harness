//! Shared LiveShare wire constants, read budgets, owner identity copy helpers, and branch lineage.
//!
//! This unit is the platform-neutral half of the TypeScript package root. It deliberately has no
//! GPUI dependency: owner host, Relay-facing gateway code, and native client adapters all consume
//! the same values and validation order.

pub mod fork_lineage;
pub mod owner_identity;
pub mod read_budgets;
pub mod viewer_channel;

pub use fork_lineage::{FORK_LINEAGE_KEY, ForkLineage, fork_lineage_value};
pub use owner_identity::{OWNER_LOGIN_REQUIRED, RELAY_UPGRADE_REQUIRED, identity_subject_label};
pub use read_budgets::{
    STREAM_BATCH_MAX, STREAM_BATCH_WINDOW_MS, STREAM_POLL_HOLD_MS, STREAM_POLL_SLACK_MS,
    VIEWER_READ_TIMEOUT_MS,
};
pub use viewer_channel::{
    LIVESHARE_VIEWER_GLOBAL, VIEWER_READ_ONLY_CODE, ViewerAnswer, ViewerAssetBody,
    ViewerAssetRequest, ViewerCallRequest, ViewerRequest, ViewerStreamCancelRequest,
    ViewerStreamNextRequest, ViewerStreamOpenRequest, ViewerStreamValue, is_record,
    parse_viewer_request, stream_id, viewer_read_only_answer, viewer_request_target,
};
