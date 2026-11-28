//! Migration unit `u149c`: localized Cron descriptions (`task-cron.ts`) and
//! the durable task-tab recovery store (`task-tab-bindings.ts`).
//!
//! The cron description layer — `parseCronExpression`, `cronPreview`, and the
//! whole phrase composition with its localized dictionaries — is the exact
//! port already landed in [`crate::units::u148a::task_cron`] (one crate, one
//! implementation of one oracle file); this unit re-exports it so the unit
//! contract surface is complete without duplicating the logic. The
//! cron-description behaviors the oracle's `task-cron.client.spec.ts` pins are
//! covered by the tests inside that module.
//!
//! [`task_tab_bindings`] is this unit's own port: the exact document shape,
//! key prefix, committed-layout pruning, and malformed-entry tolerance of
//! `task-tab-bindings.ts`, verified against the behaviors of the oracle's
//! `task-tab-bindings.client.spec.ts`. The browser's `localStorage` is the
//! [`task_tab_bindings::TabBindingStorage`] cross-lane facade: the integration
//! layer binds it to the platform key-value store, and
//! [`task_tab_bindings::MemoryTabBindingStorage`] is the in-memory fallback.

pub mod task_tab_bindings;

pub use crate::units::u148a::task_cron::{
    CronFieldView, ParsedCronView, cron_preview, month_name_long, parse_cron_expression,
};
