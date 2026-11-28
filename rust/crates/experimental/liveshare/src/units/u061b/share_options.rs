//! Share-owner page input wiring.
use super::owner_shares::OwnerShares;
use std::sync::Arc;
#[derive(Clone)]
pub struct ShareDialogOwnerRequest {
    pub relay: Option<String>,
    pub auto_share: bool,
    pub session_id: Option<String>,
}
pub type SessionUrl = Arc<dyn Fn(Option<&str>) -> String + Send + Sync>;
pub struct SharePageOptions {
    pub shares: Arc<dyn OwnerShares>,
    pub relay: Option<String>,
    pub auto_share: bool,
    pub share: ShareDialogOwnerRequest,
    pub session_url: SessionUrl,
}
