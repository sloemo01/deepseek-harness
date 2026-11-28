//! The owner's share management as one Typert Remote service.
//!
//! Behavior port of `host/share-remote.ts`. Every method delegates to the one
//! [`OwnerShareOperations`] implementation that owns each share-management side effect,
//! so the owner page gains a Remote surface without a second copy. The gateway decides
//! each call through remote access, so a `share-viewer` peer is refused before a method
//! runs; the owner peer reaches the one implementation.

use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::units::u049d::{
    AddShareSessionsRequest, CreateShareRequest, LiveshareError, LiveshareResult,
    OwnerIdentityRequest, SetRelayRequest, SetShareCapabilitiesRequest, ShareAuditRequest,
    StopShareRequest, TestPublishRequest, UpdateSharePermissionsRequest,
};

use super::share_operations::OwnerShareOperations;

/// Remote namespace the service registers under.
pub const LIVESHARE_SHARES_NAMESPACE: &str = "liveshareShares";

/// Every method name the surface exposes, in declaration order.
pub const LIVESHARE_SHARES_METHODS: [&str; 13] = [
    "create",
    "addSessions",
    "list",
    "stop",
    "updatePermissions",
    "setCapabilities",
    "capabilities",
    "relay",
    "setRelay",
    "identity",
    "audit",
    "testRelay",
    "testPublish",
];

fn invalid_arguments(method: &str, error: serde_json::Error) -> LiveshareError {
    LiveshareError::new(
        format!("liveshareShares/{method}"),
        format!("invalid arguments: {error}"),
    )
}

fn unknown_method(method: &str) -> LiveshareError {
    LiveshareError::new(
        format!("liveshareShares/{method}"),
        format!("unknown liveshareShares method {method}"),
    )
}

fn decode<T: DeserializeOwned>(method: &str, payload: &Value) -> LiveshareResult<T> {
    serde_json::from_value(payload.clone()).map_err(|error| invalid_arguments(method, error))
}

fn encode<T: serde::Serialize>(method: &str, value: &T) -> LiveshareResult<Value> {
    serde_json::to_value(value).map_err(|error| {
        LiveshareError::new(
            format!("liveshareShares/{method}"),
            format!("unserializable result: {error}"),
        )
    })
}

/// Owner-only Remote surface over the share-management operations.
pub struct LiveshareShares {
    operations: Arc<dyn OwnerShareOperations>,
}

impl LiveshareShares {
    /// Wrap the owner operations implemented in the host's assembly.
    pub fn new(operations: Arc<dyn OwnerShareOperations>) -> Self {
        Self { operations }
    }

    /// The wrapped operations, for direct in-process callers.
    pub fn operations(&self) -> &Arc<dyn OwnerShareOperations> {
        &self.operations
    }

    /// Dispatch one Remote call by method name against its JSON payload, exactly as the
    /// Typert runtime routes a `liveshareShares` invocation to the decorated method.
    ///
    /// Methods whose oracle signature takes no request object read `null` payloads;
    /// every other method decodes its single request object from the payload.
    pub async fn call(&self, method: &str, payload: &Value) -> LiveshareResult<Value> {
        match method {
            "create" => {
                let request: CreateShareRequest = decode(method, payload)?;
                encode(method, &self.operations.create(request).await?)
            }
            "addSessions" => {
                let request: AddShareSessionsRequest = decode(method, payload)?;
                encode(method, &self.operations.add_sessions(request).await?)
            }
            "list" => encode(method, &self.operations.list().await?),
            "stop" => {
                let request: StopShareRequest = decode(method, payload)?;
                encode(method, &self.operations.stop(request).await?)
            }
            "updatePermissions" => {
                let request: UpdateSharePermissionsRequest = decode(method, payload)?;
                encode(method, &self.operations.update_permissions(request).await?)
            }
            "setCapabilities" => {
                let request: SetShareCapabilitiesRequest = decode(method, payload)?;
                encode(method, &self.operations.set_capabilities(request).await?)
            }
            "capabilities" => encode(method, &self.operations.capabilities()?),
            "relay" => encode(method, &self.operations.relay()?),
            "setRelay" => {
                let request: SetRelayRequest = decode(method, payload)?;
                encode(method, &self.operations.set_relay(request).await?)
            }
            "identity" => {
                let request: OwnerIdentityRequest = decode(method, payload)?;
                encode(method, &self.operations.identity(request).await?)
            }
            "audit" => {
                let request: ShareAuditRequest = decode(method, payload)?;
                encode(method, &self.operations.audit(request).await?)
            }
            "testRelay" => encode(method, &self.operations.test_relay().await?),
            "testPublish" => {
                let request: TestPublishRequest = decode(method, payload)?;
                encode(method, &self.operations.test_publish(request).await?)
            }
            _ => Err(unknown_method(method)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u049d::{OwnerRelayState, ShareCapabilityOffers};

    struct NoopOperations;

    #[dsh_prelude::async_trait]
    impl OwnerShareOperations for NoopOperations {
        async fn create(
            &self,
            _request: CreateShareRequest,
        ) -> LiveshareResult<crate::units::u049d::CreatedShare> {
            unreachable!()
        }
        async fn add_sessions(
            &self,
            _request: AddShareSessionsRequest,
        ) -> LiveshareResult<crate::units::u049d::ShareSessions> {
            unreachable!()
        }
        async fn list(&self) -> LiveshareResult<crate::units::u049d::OwnerShareList> {
            unreachable!()
        }
        async fn stop(
            &self,
            _request: StopShareRequest,
        ) -> LiveshareResult<crate::units::u049d::StopShareResult> {
            unreachable!()
        }
        async fn update_permissions(
            &self,
            _request: UpdateSharePermissionsRequest,
        ) -> LiveshareResult<crate::units::u049d::SharePermissions> {
            unreachable!()
        }
        async fn set_capabilities(
            &self,
            _request: SetShareCapabilitiesRequest,
        ) -> LiveshareResult<crate::units::u049d::ShareCapabilities> {
            unreachable!()
        }
        fn capabilities(&self) -> LiveshareResult<ShareCapabilityOffers> {
            Ok(ShareCapabilityOffers {
                capabilities: Vec::new(),
            })
        }
        fn relay(&self) -> LiveshareResult<OwnerRelayState> {
            Ok(OwnerRelayState::default())
        }
        async fn set_relay(&self, _request: SetRelayRequest) -> LiveshareResult<OwnerRelayState> {
            unreachable!()
        }
        async fn identity(
            &self,
            _request: OwnerIdentityRequest,
        ) -> LiveshareResult<crate::units::u049d::OwnerIdentityStatus> {
            unreachable!()
        }
        async fn audit(
            &self,
            _request: ShareAuditRequest,
        ) -> LiveshareResult<crate::units::u049d::ShareAudit> {
            unreachable!()
        }
        async fn test_relay(&self) -> LiveshareResult<crate::units::u049d::RelayConnectivityView> {
            unreachable!()
        }
        async fn test_publish(
            &self,
            _request: TestPublishRequest,
        ) -> LiveshareResult<crate::units::u049d::RelayPublishView> {
            unreachable!()
        }
    }

    #[tokio::test]
    async fn parameterless_methods_delegate() {
        let shares = LiveshareShares::new(Arc::new(NoopOperations));
        let capabilities = shares.call("capabilities", &Value::Null).await.unwrap();
        assert_eq!(capabilities, serde_json::json!({"capabilities": []}));
        assert!(shares.call("relay", &Value::Null).await.is_ok());
    }

    #[tokio::test]
    async fn unknown_methods_are_refused_in_namespace() {
        let shares = LiveshareShares::new(Arc::new(NoopOperations));
        let error = shares.call("explode", &Value::Null).await.unwrap_err();
        assert!(error.code.starts_with("liveshareShares/"));
    }
}
