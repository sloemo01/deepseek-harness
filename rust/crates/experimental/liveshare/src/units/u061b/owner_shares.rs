//! Typed owner share-management Remote facade.
use crate::units::u049d::OwnerIdentityStatus as HostOwnerIdentityStatus;
use crate::units::u049d::{
    AddShareSessionsRequest, CreateShareRequest, CreatedShare, OwnerIdentityRequest,
    OwnerRelayState, OwnerShareList, RelayConnectivityView, RelayPublishView, SetRelayRequest,
    SetShareCapabilitiesRequest, ShareAudit, ShareAuditRequest, ShareCapabilities,
    ShareCapabilityOffers, SharePermissions, ShareSessions, StopShareRequest, StopShareResult,
    TestPublishRequest, UpdateSharePermissionsRequest,
};
use async_trait::async_trait;
use serde_json::Value;
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteResult<T> {
    Ok(T),
    Err {
        code: String,
        message: String,
        details: Value,
    },
}
impl<T> RemoteResult<T> {
    pub fn ok(value: T) -> Self {
        Self::Ok(value)
    }
    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Ok(_))
    }
    pub fn value(self) -> Option<T> {
        match self {
            Self::Ok(value) => Some(value),
            Self::Err { .. } => None,
        }
    }
}
#[async_trait]
pub trait OwnerShares: Send + Sync {
    async fn create(
        &self,
        request: CreateShareRequest,
    ) -> Result<RemoteResult<CreatedShare>, String>;
    async fn add_sessions(
        &self,
        request: AddShareSessionsRequest,
    ) -> Result<RemoteResult<ShareSessions>, String>;
    async fn list(&self) -> Result<RemoteResult<OwnerShareList>, String>;
    async fn stop(
        &self,
        request: StopShareRequest,
    ) -> Result<RemoteResult<StopShareResult>, String>;
    async fn update_permissions(
        &self,
        request: UpdateSharePermissionsRequest,
    ) -> Result<RemoteResult<SharePermissions>, String>;
    async fn set_capabilities(
        &self,
        request: SetShareCapabilitiesRequest,
    ) -> Result<RemoteResult<ShareCapabilities>, String>;
    async fn capabilities(&self) -> Result<RemoteResult<ShareCapabilityOffers>, String>;
    async fn relay(&self) -> Result<RemoteResult<OwnerRelayState>, String>;
    async fn set_relay(
        &self,
        request: SetRelayRequest,
    ) -> Result<RemoteResult<OwnerRelayState>, String>;
    async fn identity(
        &self,
        request: OwnerIdentityRequest,
    ) -> Result<RemoteResult<HostOwnerIdentityStatus>, String>;
    async fn audit(&self, request: ShareAuditRequest) -> Result<RemoteResult<ShareAudit>, String>;
    async fn test_relay(&self) -> Result<RemoteResult<RelayConnectivityView>, String>;
    async fn test_publish(
        &self,
        request: TestPublishRequest,
    ) -> Result<RemoteResult<RelayPublishView>, String>;
}
