//! Owner display facts shared with surfaces that do not receive owner status as props.
use super::{
    owner_identity::{OwnerIdentityState, read_owner_identity},
    owner_shares::{OwnerShares, RemoteResult},
    store::SnapshotStore,
};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnerDisplay {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}
fn store() -> &'static SnapshotStore<OwnerDisplay> {
    static STORE: OnceLock<SnapshotStore<OwnerDisplay>> = OnceLock::new();
    STORE.get_or_init(|| SnapshotStore::new(OwnerDisplay::default()))
}
pub fn owner_display_store() -> SnapshotStore<OwnerDisplay> {
    store().clone()
}
pub fn remember_owner_display(identity: OwnerDisplay) {
    if store().get_snapshot() != identity {
        store().set(identity)
    }
}
pub fn forget_owner_display() {
    if store().get_snapshot() != OwnerDisplay::default() {
        store().set(OwnerDisplay::default())
    }
}
pub fn use_owner_display() -> OwnerDisplay {
    store().get_snapshot()
}
/// Read the owner identity the host reports and remember its display name. Failed and non-verified
/// reads forget stale names instead of keeping them.
pub async fn remember_owner_identity(shares: &dyn OwnerShares) {
    let Ok(reported) = shares
        .identity(crate::units::u049d::OwnerIdentityRequest::default())
        .await
    else {
        forget_owner_display();
        return;
    };
    let RemoteResult::Ok(identity) = reported else {
        forget_owner_display();
        return;
    };
    let value = serde_json::to_value(identity).unwrap_or(serde_json::Value::Null);
    let identity = read_owner_identity(Some(&value), "");
    if identity.state() == OwnerIdentityState::Verified {
        remember_owner_display(OwnerDisplay {
            subject_id: identity.subject_id,
            display_name: identity.display_name,
        })
    } else {
        forget_owner_display()
    }
}
