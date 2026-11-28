//! Injected faces and the Package-owned `tool.view.cordis` slot vocabulary.
//!
//! Mirrors `packages/extensions/ui-cordis/src/client/slots.ts`. The TypeScript
//! faces are consumed through the cross-lane keyed-slot system
//! (`dsh-client-ui-slots`), which the GPUI host reproduces elsewhere; this
//! module owns the vocabulary types and narrow traits so the Cordis surfaces
//! compile against an explicit seam instead of that system directly.
//!
//! Integration obligations (cross-lane, documented not implemented here):
//! - `sidebar.footer.action` registration `cordis-panel` mounting the panel face.
//! - `tool.call.toolview` registrations for `cordis_define` / `cordis_run` /
//!   `cordis_stop` / `cordis_undefine` with locale namespace [`crate::units::u098b::locales::NS`].
//! - The keyed, session-scoped child slot `tool.view.cordis` whose dynamic
//!   client registrations use `key: 'self'` bound by the Guard to the current
//!   Plugin and Package.

use serde::{Deserialize, Serialize};

use super::inventory::CordisInventory;
use super::run_card_index::CordisRunCardStore;

/// Owner currency delivered to a dynamic Package's business view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisToolViewOwnerProps {
    pub plugin_id: String,
    pub package_id: String,
    pub plugin_run_id: String,
}

/// Result of a panel lifecycle gesture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CordisActionResult {
    Ok,
    Failed { message: String },
}

impl CordisActionResult {
    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Ok)
    }
}

/// Live facts used by the read-only Define card.
pub struct CordisCardFace<'a> {
    pub inventory: &'a CordisInventory,
    /// Client activations loaded in this page; integration supplies the
    /// runner's live set snapshot.
    pub loaded: &'a [crate::units::u098a::LivePackage],
}

/// Live facts used by the Run card and its business-view ownership index.
pub struct CordisRunCardFace<'a> {
    pub inventory: &'a CordisInventory,
    pub loaded: &'a [crate::units::u098a::LivePackage],
    pub run_cards: &'a CordisRunCardStore,
}

/// Frame-wide panel verbs, mirrored from the oracle's `CordisPanelFace`.
/// Implementations are integration-owned; the panel logic in this crate only
/// consumes the seam.
pub trait CordisPanelPort {
    /// Approve one pending run approval request.
    fn approve(&mut self, request_id: &str, approve_future_versions: bool);
    /// Decline one pending run approval request.
    fn decline(&mut self, request_id: &str);
    /// Stop one Plugin while retaining its immutable Packages.
    fn stop(&mut self, session_id: &str, plugin_id: &str) -> CordisActionResult;
    /// Stop and remove one Plugin together with every Package.
    fn remove(&mut self, session_id: &str, plugin_id: &str) -> CordisActionResult;
    /// Re-read the frame-wide Plugin inventory.
    fn refresh(&mut self);
}
