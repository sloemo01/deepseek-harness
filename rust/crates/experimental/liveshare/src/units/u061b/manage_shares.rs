//! Platform-neutral state machine backing the manage-shares dialog.
use super::owner_shares::{OwnerShares, RemoteResult};
use crate::units::u049d::{OwnerShareView, StopShareRequest};
use std::sync::Arc;
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManageSharesError {
    Transport(String),
    Host(String),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManageSharesState {
    Loading,
    Empty,
    Error(ManageSharesError),
    Ready,
}
#[derive(Clone, Debug, Default)]
pub struct ManageSharesModel {
    pub shares: Vec<OwnerShareView>,
    pub state: Option<ManageSharesState>,
    pub primary_session: std::collections::HashMap<String, String>,
    pub stopping: Option<String>,
    pub confirm_stop: Option<String>,
}
impl ManageSharesModel {
    pub fn share_or_default(&self, share_id: &str) -> Option<String> {
        self.primary_session.get(share_id).cloned().or_else(|| {
            self.shares
                .iter()
                .find(|s| s.share_id == share_id)
                .and_then(|s| s.session_ids.first().cloned())
        })
    }
    pub async fn load(&mut self, shares: &dyn OwnerShares) {
        self.state = Some(ManageSharesState::Loading);
        match shares.list().await {
            Err(error) => {
                self.state = Some(ManageSharesState::Error(ManageSharesError::Transport(
                    error,
                )))
            }
            Ok(RemoteResult::Err { code, .. }) => {
                self.state = Some(ManageSharesState::Error(ManageSharesError::Host(code)))
            }
            Ok(RemoteResult::Ok(list)) => {
                self.shares = list.shares;
                self.state = Some(if self.shares.is_empty() {
                    ManageSharesState::Empty
                } else {
                    ManageSharesState::Ready
                });
            }
        }
    }
    pub async fn stop(&mut self, shares: Arc<dyn OwnerShares>, share_id: &str) {
        self.stopping = Some(share_id.to_owned());
        let result = shares
            .stop(StopShareRequest {
                share_id: share_id.to_owned(),
            })
            .await;
        self.stopping = None;
        self.confirm_stop = None;
        match result {
            Err(error) => {
                self.state = Some(ManageSharesState::Error(ManageSharesError::Transport(
                    error,
                )))
            }
            Ok(RemoteResult::Err { code, .. }) => {
                self.state = Some(ManageSharesState::Error(ManageSharesError::Host(code)))
            }
            Ok(RemoteResult::Ok(_)) => self.load(&*shares).await,
        }
    }
    pub fn select_primary(&mut self, share_id: &str, session_id: &str) {
        self.primary_session
            .insert(share_id.to_owned(), session_id.to_owned());
    }
    pub fn request_stop(&mut self, share_id: &str) {
        self.confirm_stop = Some(share_id.to_owned());
    }
    pub fn cancel_stop(&mut self) {
        self.confirm_stop = None;
    }
}
