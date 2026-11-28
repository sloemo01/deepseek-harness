//! Canonical Chat ownership for assistant Markdown derivation and rendering.
//!
//! These APIs were initially landed beside row-chrome migration units. `u115a`
//! is the export owner for the ChatView/AssistantMarkdown oracle surface; the
//! compatibility unit remains available for existing migration consumers.

pub use crate::units::u116b::assistant::{
    AssistantMarkdownFlags, AssistantMarkdownItem, AssistantNodeDerivation,
    AssistantTurnProcessInput, FileTriggerTarget, assistant_markdown_flags,
    assistant_markdown_items, derive_assistant_node, file_media_url, file_trigger_target,
    interrupted_marker_visible, is_absolute_workspace_path, local_path_media_url,
    rc_reasoning_toggle, render_assistant_markdown,
};
