//! Native client registration plan. GPUI applications choose an owner page or viewer page target;
//! this module separates registration from rendering exactly as the client index does.
use super::owner_shares::OwnerShares;
use std::sync::Arc;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientFaceKind {
    Owner,
    Viewer,
    Neither,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewerPageTarget {
    pub base_path: String,
    pub share_id: String,
    pub session_id: Option<String>,
}
pub fn classify_face(viewer: Option<&ViewerPageTarget>) -> ClientFaceKind {
    if viewer.is_some() {
        ClientFaceKind::Viewer
    } else {
        ClientFaceKind::Owner
    }
}
pub struct LiveShareClientPlan {
    pub face: ClientFaceKind,
    pub shares: Option<Arc<dyn OwnerShares>>,
    pub viewer: Option<ViewerPageTarget>,
}
impl LiveShareClientPlan {
    pub fn owner(shares: Arc<dyn OwnerShares>) -> Self {
        Self {
            face: ClientFaceKind::Owner,
            shares: Some(shares),
            viewer: None,
        }
    }
    pub fn viewer(target: ViewerPageTarget) -> Self {
        Self {
            face: ClientFaceKind::Viewer,
            shares: None,
            viewer: Some(target),
        }
    }
    pub fn neither() -> Self {
        Self {
            face: ClientFaceKind::Neither,
            shares: None,
            viewer: None,
        }
    }
}
