//! Migration unit `u158a` for `packages/client/ui-jobs`: the presentation
//! components (`JobsSection`, `JobsRunningIndicator`), the per-session fold
//! store (`jobs-store.ts`), the `job` dictionaries (`locales.ts`), the
//! terminal output panel as `JobsSection` configures `TerminalBlock`, and the
//! ANSI output parsing it depends on. See `README.md` for the integration
//! contract with the controller lanes.

pub mod ansi;
pub mod copy;
mod locales_data;
pub mod model;
pub mod style;
pub mod terminal;
pub mod views;

pub use copy::{JobsCopy, NAMESPACE};
pub use model::*;
pub use views::{
    JobsSectionActions, JobsSectionView, StreamStop, jobs_running_indicator, watch_indicator_rows,
};

/// Host plugin body (`src/index.ts`): the node half has no behavior.
pub fn apply() {}
