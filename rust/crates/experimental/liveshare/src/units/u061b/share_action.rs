//! Share toolbar action's closed/share/manage state machine.
use super::share_navigation::{open_managed_session, remember_managed_share};
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShareActionView {
    Closed,
    Share,
    Manage,
}
#[derive(Clone, Debug)]
pub struct ShareActionModel {
    pub view: ShareActionView,
    pub session_id: String,
    pub relay: Option<String>,
    pub relay_loaded_once: bool,
}
impl ShareActionModel {
    pub fn new(session_id: impl Into<String>) -> Self {
        Self {
            view: ShareActionView::Closed,
            session_id: session_id.into(),
            relay: None,
            relay_loaded_once: false,
        }
    }
    pub fn open_share(&mut self, relay: Option<String>) {
        self.view = ShareActionView::Share;
        if !self.relay_loaded_once {
            self.relay = relay;
            self.relay_loaded_once = true
        }
    }
    pub fn close(&mut self) {
        self.view = ShareActionView::Closed
    }
    pub fn open_manage(&mut self) {
        self.view = ShareActionView::Manage
    }
    pub fn open_managed_share(&self, target_session_id: &str) {
        remember_managed_share(target_session_id);
        if target_session_id != self.session_id {
            open_managed_session(target_session_id)
        }
    }
}
