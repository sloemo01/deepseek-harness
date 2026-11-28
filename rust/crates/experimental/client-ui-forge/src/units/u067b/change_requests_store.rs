//! Expansion choices of the change-request cards of one Session.

pub use crate::units::u048a::changes_store::ChangeRequestsSectionState;

/// Declare the initial store state. The store engine lane owns subscription/persistence; the state
/// and both writes are exactly local and synchronous.
pub fn create_change_requests_section_state() -> ChangeRequestsSectionState {
    ChangeRequestsSectionState::default()
}
