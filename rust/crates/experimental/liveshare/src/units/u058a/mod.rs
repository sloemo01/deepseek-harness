//! Owner-facing share records shared by the Host routes and the Typert Remote contract.
//!
//! Migration of `packages/experimental/liveshare/src/share-api-types.ts`. Every field is the JSON
//! the owner browser already received from the same-origin routes. The canonical serde types were
//! migrated once inside `u049d::types` because that unit's owner operations persist and publish the
//! same records; this unit re-exports them and owns the typed `RemoteErrorDetailsMap` contract the
//! protocol declaration merging expresses in TypeScript.

pub mod api_types;
pub mod error_details;

pub use api_types::*;
pub use error_details::*;
