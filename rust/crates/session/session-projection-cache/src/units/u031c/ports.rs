//! Narrow capability ports consumed by the projection cache.
//!
//! These traits preserve the TypeScript service's dependency seams without
//! moving the projection registry, session store, or Cordis event bus into
//! this ownership unit. Integration code adapts the registry and session
//! store to these exact synchronous/asynchronous contracts.

use super::session_types::{EventEnvelope, SessionHeader, SessionLogOffset, SessionRef};
use dsh_prelude::async_trait;

use super::spec::{ProjectionCheckpoint, ProjectionSnapshot, ProjectionValues};

/// Result of a cold restore: client-visible values at the supplied log end
/// plus the refreshed host-side rows eligible for durable write-back.
#[derive(Debug, Clone, PartialEq)]
pub struct RestoredProjection {
    pub snapshot: ProjectionSnapshot,
    pub checkpoint: ProjectionCheckpoint,
}

/// The exact projection-registry operations the persisted cache consumes.
///
/// Implementations must apply the registry's version checks and schemas:
/// `view_checkpoint` serves only live, wire-visible, version-matching rows;
/// `restore` rejects a partial suffix when any live row is unusable; and
/// `checkpoint` returns detached plain-JSON state for live units plus the
/// last cell of released units.
pub trait ProjectionRegistryPort: Send + Sync {
    /// View stored checkpoint rows without touching the session log.
    fn view_checkpoint(
        &self,
        checkpoint: &ProjectionCheckpoint,
        keys: Option<&[String]>,
    ) -> ProjectionValues;

    /// Snapshot every persisted unit state for one live session.
    fn checkpoint(&self, session: &SessionRef) -> ProjectionCheckpoint;

    /// Restore an exact cut onto an already-prepared live session.
    fn hydrate(
        &self,
        session: &SessionRef,
        checkpoint: &ProjectionCheckpoint,
        events: &[EventEnvelope],
        base_seq: SessionLogOffset,
    ) -> Result<ProjectionSnapshot, String>;

    /// Cold-fold a stored log suffix, seeding from identity-checked rows.
    fn restore(
        &self,
        checkpoint: &ProjectionCheckpoint,
        events: &[EventEnvelope],
        base_seq: SessionLogOffset,
        header: &SessionHeader,
        inherited_event_count: SessionLogOffset,
    ) -> Result<RestoredProjection, String>;
}

/// The live-session durability barrier the cache needs from the session store.
///
/// The adapter must perform the source service's object-identity check: flush
/// only when the store's current entry for `session.id` is the same live
/// session object, and treat an already-detached entry as a no-op.
#[async_trait]
pub trait SessionStorePort: Send + Sync {
    /// Flush the session log when this exact live object is still attached.
    async fn flush_live_session(&self, session: &SessionRef) -> Result<(), String>;
}
