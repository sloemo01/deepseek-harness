//! Owner state file: the Relay override, the shares this host restores, and the Relay rows
//! it owes.
//!
//! Migration of `host/owner-persistence.ts`. The canonical translation — validation, the legacy
//! `sessionId`/`approval` migrations, and the atomic private write — lives in
//! `crate::units::u049d::owner` with the credential file it sits beside; this module re-exports
//! the persistence surface so the owner state contract reads as one API.

pub use crate::units::u049d::owner::{
    LoadedOwnerState, OwnerCredentialFacts, OwnerShare, PendingRelayRemoval, PersistedOwnerShare,
    ShareAccessSummary, StoredOwnerCredential, clear_owner_credential, decode_owner_credential,
    load_owner_credential, load_owner_state, owner_credential_state,
    reported_owner_credential_expiry, save_owner_credential, write_owner_state,
};
pub use crate::units::u049d::types::AccessMode;

/// Read the mode a state file stored, mapping the retired `approval` spelling to `selected`.
pub fn stored_access_mode(mode: AccessMode) -> AccessMode {
    mode.stored()
}
