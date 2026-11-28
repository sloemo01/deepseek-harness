//! Migration unit `u061c`: LiveShare viewer status surface, owner host support
//! modules, and owner-gateway primitives.
//!
//! Behavior ports of:
//! - `client/viewer-status.ts` and `client/viewer-status-banner.ts` ([viewer_status],
//!   [viewer_status_banner])
//! - `host/bundle-titles.ts` ([bundle_titles])
//! - `host/relay-fetch.ts` and `host/relay-h2-idle.ts` ([relay_transport])
//! - `host/share-operations.ts` and `host/share-remote.ts` ([share_operations], [share_remote])
//! - `host/shareable-catalog.ts` ([shareable_catalog])
//! - `host/source-sessions.ts` ([source_sessions])
//! - `host/viewer-assets.ts` ([viewer_assets])
//! - `host/viewer-principal.ts` ([viewer_principal])
//! - `owner-gateway/cli.ts` ([gateway_cli])
//!
//! The remaining oracle files of this unit — `host/base64-url.ts`, `host/relay-url.ts`,
//! `host/wire-json.ts`, `host/fork-ceiling.ts`, `host/fork-errors.ts`,
//! `host/owner-credential-file.ts`, `host/owner-types.ts`,
//! `host/viewer-capability-selection.ts`, `host/viewer-capability-types.ts`,
//! `owner-gateway/pending-rpc.ts`, `owner-gateway/registration-url.ts`,
//! `owner-gateway/relay-refusal.ts`, and `owner-gateway/retry-backoff.ts` — are already
//! implemented behavior-for-behavior in `crate::units::u049d`; [oracle_surface] re-exports
//! those implementations under this unit's source-file mapping so the unit surface is
//! complete without a second competing copy.

pub mod bundle_titles;
pub mod gateway_cli;
pub mod oracle_surface;
pub mod relay_transport;
pub mod share_operations;
pub mod share_remote;
pub mod shareable_catalog;
pub mod source_sessions;
pub mod viewer_assets;
pub mod viewer_principal;
pub mod viewer_status;
pub mod viewer_status_banner;

pub use bundle_titles::*;
pub use oracle_surface::*;
pub use relay_transport::*;
pub use share_operations::*;
pub use share_remote::*;
pub use shareable_catalog::*;
pub use source_sessions::*;
pub use viewer_assets::*;
pub use viewer_principal::*;
pub use viewer_status::*;
pub use viewer_status_banner::*;
