//! Adapter from Controller session references to the skill catalog lease port.

use dsh_api_session_controller::units::u003::SessionReference;
use dsh_prelude::futures::future::LocalBoxFuture;

use super::catalog::SessionLease;

/// A skill-catalog lease backed by the exact Controller reference retained by
/// the caller. Dropping this adapter drops that reference with its normal
/// release semantics; `wait_open` is the reference's shared initial-open wait,
/// not a second history open.
pub struct ControllerSessionLease {
    reference: SessionReference,
}

impl ControllerSessionLease {
    pub fn new(reference: SessionReference) -> Self {
        Self { reference }
    }

    pub fn reference(&self) -> &SessionReference {
        &self.reference
    }
}

impl SessionLease for ControllerSessionLease {
    fn wait_open(&self) -> LocalBoxFuture<'_, Result<(), String>> {
        Box::pin(async move { self.reference.ready().await.map(|_| ()) })
    }
}
