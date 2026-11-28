//! Owner-facing share API records.
//!
//! These records are migrated once in `crate::units::u049d::types` — the unit whose owner
//! operations read and write the same JSON — and re-exported here so the share API surface reads
//! as one module. Field-for-field parity with `share-api-types.ts` is pinned by the serde
//! attributes on the canonical types.

pub use crate::units::u049d::types::{
    AccessMode, AddShareSessionsRequest, ClaimOutcome, CreateShareRequest, CreatedShare,
    LiveshareError, LiveshareResult, OWNER_LOGIN_REQUIRED, OwnerIdentityRequest,
    OwnerIdentityState, OwnerIdentityStatus, OwnerRelayState, OwnerShareList, OwnerShareView,
    RELAY_UPGRADE_REQUIRED, RelayConnectivityView, RelayPublishView, SetRelayRequest,
    SetShareCapabilitiesRequest, ShareAccess, ShareAccessSelection, ShareAudit,
    ShareAuditEntryView, ShareAuditRequest, ShareCapabilities, ShareCapabilityGroup,
    ShareCapabilityOffers, SharePermissions, ShareSessions, StopShareRequest, StopShareResult,
    TestPublishRequest, UpdateSharePermissionsRequest, ViewerPluginAccess, ViewerPluginPolicy,
    ViewerPluginPolicyMode, ViewerSessionMode, identity_subject_label,
};
