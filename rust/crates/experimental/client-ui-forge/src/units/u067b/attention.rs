//! Attention-indicator derivation.

use crate::units::u044::types::ForgePanelState;
use crate::units::u048a::status::needs_attention;

/// Whether the Session panel toggle carries the yellow attention dot.
pub fn attention_needed(state: Option<&ForgePanelState>) -> bool {
    state.is_some_and(|state| state.change_requests.iter().any(needs_attention))
}
