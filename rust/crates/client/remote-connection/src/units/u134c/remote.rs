//! Narrow cross-lane remote facades.
//!
//! The generated Typert client is owned by another migration lane. These traits
//! expose exactly the methods this feature consumes; integration adapts the
//! generated client to them without changing this unit's state machines.

use dsh_prelude::{anyhow, async_trait};

use super::super::u134a::{
    PairingDecision, PairingDecisionResult, PairingRequestId, PairingRequestsValue,
    RemoteConnectionStatus, RemoteLoginState, RemoteLoginTicket,
};
use super::types::RemoteOutcome;

/// Owner-authenticated login-link reader.
#[async_trait]
pub trait LoginLinkRemote: Send + Sync {
    async fn login_url(&self) -> Result<RemoteOutcome<String>, anyhow::Error>;
}

/// Clipboard writer returning true only after a successful write.
#[async_trait]
pub trait ClipboardWriter: Send + Sync {
    async fn write(&self, text: &str) -> Result<bool, anyhow::Error>;
}

/// Generated owner-authenticated remote connection methods.
#[async_trait]
pub trait RemoteConnectionRemote: Send + Sync {
    async fn status(
        &self,
        ticket: Option<&str>,
    ) -> Result<RemoteOutcome<RemoteConnectionStatus>, anyhow::Error>;
    async fn create(&self) -> Result<RemoteOutcome<RemoteLoginTicket>, anyhow::Error>;
    async fn cancel(&self, id: &str) -> Result<RemoteOutcome<RemoteLoginState>, anyhow::Error>;
}

/// Owner-only pairing mutation.
#[async_trait]
pub trait PairingDecisionRemote: Send + Sync {
    async fn decide_pairing(
        &self,
        id: &PairingRequestId,
        decision: PairingDecision,
    ) -> Result<RemoteOutcome<PairingDecisionResult>, anyhow::Error>;
}

/// Owner-authenticated pairing list read.
#[async_trait]
pub trait PairingRequestsRemote: Send + Sync {
    async fn pairing_requests(&self) -> Result<RemoteOutcome<PairingRequestsValue>, anyhow::Error>;
}

/// Confirms removal of a decided row from every mounted resource before the notice resolves.
#[async_trait]
pub trait PairingConfirmation: Send + Sync {
    async fn confirmed(&self, id: &PairingRequestId);
}
