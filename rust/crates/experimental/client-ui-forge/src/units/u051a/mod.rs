//! Host-side forge panel behavior migrated from `local-diff.ts`, `panel.ts`,
//! `states.ts`, and `viewer-lists.ts`.
//!
//! The deep filesystem/Git primitives were already ported in `u044`; this unit
//! exposes the exact `u051` contract, fills the orchestration state machines,
//! and keeps service dependencies behind narrow facades so the host wiring lane
//! can bind Cordis services without this module knowing their concrete types.

pub mod local_diff;
pub mod panel;
pub mod states;
pub mod viewer_lists;
