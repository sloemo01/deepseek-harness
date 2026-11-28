//! Migration unit `u150c`: the per-provider editor card (`ProviderEditor.tsx`).
//!
//! Platform-neutral logic (draft extraction, minimal path-op diffs, layout and
//! credential-reference resolution, schema projection) lives in [`logic`];
//! the GPUI render adapter is [`ProviderEditor`]. Host writes go through the
//! narrow [`ProviderEditorHost`] facade, which `WriteOperationsHost` adapts
//! from the shared `u155c` write host.

// The native control mirror includes the complete field/select/button surface;
// this unit consumes only the subset needed by the provider editor.
#[allow(dead_code)]
pub(crate) mod controls;
mod editor;
mod host;
mod logic;

pub use editor::{ProviderEditor, ProviderEditorConfig, ProviderEditorEvent, model_drafts};
pub use host::{EditorReply, ProviderEditorHost, WriteOperationsHost};
pub use logic::{
    EditorLayout, draft_at, is_record, layout_of, path_ops, ref_for, retry_node_projection,
    set_field, string_at,
};
