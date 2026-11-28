//! Migration unit `u167b`: the browser-side deliverables UI and read caches,
//! ported from the TypeScript oracle files under `packages/client/ui-deliverables/src/client/`
//! (`ChangedFiles.tsx`, `Deliverables.tsx`, `FileDiff.tsx`, `PresentRow.tsx`,
//! `PresentedFileCard.tsx`, `ReviewTab.tsx` and their CSS modules,
//! `changes-diff.ts`, `changes-summary.ts`, `file-actions.ts`,
//! `host-read-store.ts`, `index.ts`, `locales.ts`, `present-open.ts`, and
//! `review-definition.ts`).
//!
//! ## Ownership note
//!
//! The sibling unit `u167a` landed before the unit split and already carries a
//! complete native port of this behavior in the same crate. Rather than
//! forking that implementation into a competing copy, this unit exposes the
//! scoped contract at its own boundary: every module documents the oracle
//! file it ports, re-exports the shared implementation where it is
//! behaviorally exact, and implements unit-owned corrections and additions
//! locally. Integration is expected to merge the two units; the overlapping
//! files are recorded in the lane report.
//!
//! Unit-owned behavior implemented here, not in `u167a`:
//!
//! - [`present_open::encode_uri_component`] — exact `encodeURIComponent`
//!   semantics for the open-request `application` parameter; the sibling
//!   implementation uses `URLSearchParams` encoding, which differs for space
//!   and `!'()*`.
//! - [`file_actions`] — the file-action slot owner contract as a standalone
//!   typed surface.
//! - [`review_definition`] — the `changes-review` tab-type registry facts.

pub mod changed_files;
pub mod changes_diff;
pub mod changes_summary;
pub mod composition;
pub mod deliverables;
pub mod file_actions;
pub mod file_diff;
pub mod host_read_store;
pub mod locales;
pub mod present_open;
pub mod present_row;
pub mod presented_file_card;
pub mod review_definition;
pub mod review_tab;
