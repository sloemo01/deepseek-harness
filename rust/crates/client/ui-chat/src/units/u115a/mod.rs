//! `u115a` — native chat transcript surface.
//!
//! This unit owns the Rust/GPUI projection of durable conversation events into
//! visible nodes, process groups, turn navigation, transcript presentation
//! settings, scrolling decisions, Markdown rows, and localized chat chrome.
//! It deliberately exposes narrow value contracts so neighboring lanes can
//! supply persistence, session events, scroll handles, and action dispatch.
//!
//! Ownership contract for the ChatView/AssistantMarkdown oracle surface:
//! assistant Markdown, transcript view composition, statistics pills, turn
//! navigation, Markdown rendering, and compaction previews are implemented in
//! this unit. The toolkit-independent model/format/projection/settings/scroll/
//! store implementation lives in `dsh_client_ui_core::chat` and is re-exported
//! here as the stable Chat API; neighboring units must consume or compatibly
//! re-export those symbols rather than declare a second implementation.

pub mod assistant;
pub mod compaction;
mod compaction_preview;
pub mod format;
pub mod l10n;
pub mod locale;
pub mod locale_data;
pub mod locales;
pub mod markdown_view;
pub mod model;
pub mod process;
pub mod projection;
pub mod scroll;
pub mod settings;
pub mod stats_pills;
pub mod store;
pub mod transcript;
pub mod turn_navigator;
pub mod view;

pub use assistant::*;
pub use compaction::*;
pub use format::*;
pub use locale::*;
pub use markdown_view::*;
pub use model::*;
pub use projection::*;
pub use scroll::*;
pub use settings::*;
pub use stats_pills::*;
pub use store::*;
pub use turn_navigator::*;
pub use view::*;
