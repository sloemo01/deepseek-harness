//! LiveShare owner host: fork authorization policy, forked-child tool guard, owner
//! authorization transactions, owner-state host claim, owner sign-in HTTP routes, and
//! owner state persistence.
//!
//! Migration of `packages/experimental/liveshare/src/host/{fork-policy,fork-tool-guard,
//! owner-authorization,owner-host-claim,owner-http-routes,owner-persistence,shared-tools}.ts`.
//! Behavior already migrated once inside `u049d` — the fork decision core, the shared tool
//! table, and the owner state file — is re-exported rather than duplicated, so both units read
//! one canonical implementation of the same wire and persistence contract.

pub mod fork_policy;
pub mod fork_tool_guard;
pub mod owner_authorization;
pub mod owner_host_claim;
pub mod owner_http_routes;
pub mod owner_persistence;
pub mod shared_tools;

pub use fork_policy::*;
pub use fork_tool_guard::*;
pub use owner_authorization::*;
pub use owner_host_claim::*;
pub use owner_http_routes::*;
pub use owner_persistence::*;
pub use shared_tools::*;
