//! Platform-neutral document-preview behavior for migration unit `u166a`.
//!
//! This unit owns exact browser-independent semantics: file-address grammar,
//! suffix registration and ordering, resource invalidation, frontmatter and
//! Markdown image resolution, HTML bootstrap/packing, delimited spreadsheets,
//! localization-independent failure decisions, and tab-local document view
//! state. Browser-only DOM operations and heavyweight XLS/XLSX/PDF/Office
//! engines are represented as narrow documented facades rather than imitated.

pub mod document;
pub mod excel;
pub mod html;
pub mod markdown;
pub mod pdf;
pub mod state;
pub mod text;
pub mod workspace;

pub use document::*;
pub use excel::*;
pub use html::*;
pub use markdown::*;
pub use pdf::*;
pub use state::*;
pub use text::*;
pub use workspace::*;

pub use crate::units::u164a::failure::{
    EmptyFailureRecourse, empty_failure_recourse, failure_key, human_bytes,
};
pub use crate::units::u164a::model::{
    DocumentFileBytes, DocumentPreviewConfig, ExcelLimits, OfficeLimits, RemoteFailure,
    SessionFile as ModelSessionFile,
};

/// Host Loader entry behavior: preview behavior belongs to the Client and the
/// Host plugin intentionally registers no runtime behavior.
pub fn apply() {}
