//! GPUI adapters for the client-facing owner and viewer surfaces.
//!
//! The owner dialog and management table share their exact native implementation with the host
//! surface already ported in `u049a`; this unit owns the client-facing construction and state
//! mapping rather than duplicating pixels.
use super::{manage_shares::ManageSharesModel, share_action::ShareActionModel};
use crate::units::u049a::ui::{ShareDialogMode, ShareDialogView};
use crate::units::u049d::OwnerShareView;
use dsh_ui_prelude::gpui::Context;

/// Construct the share dialog shown by the toolbar action.
pub fn share_action_dialog(
    model: &ShareActionModel,
    session_title: impl Into<String>,
    cx: &mut Context<ShareDialogView>,
) -> ShareDialogView {
    let mut view = ShareDialogView::new(cx, model.session_id.clone(), session_title);
    view.set_mode(ShareDialogMode::Create, cx);
    if let Some(relay) = &model.relay {
        view.relay_input = relay.clone();
        view.relay_saved = Some(relay.clone());
    }
    view
}

/// Construct the manage-shares surface and mirror the platform-neutral model's rows.
pub fn manage_shares_dialog(
    model: &ManageSharesModel,
    session_id: impl Into<String>,
    session_title: impl Into<String>,
    cx: &mut Context<ShareDialogView>,
) -> ShareDialogView {
    let mut view = ShareDialogView::new(cx, session_id, session_title);
    view.set_mode(ShareDialogMode::Manage, cx);
    view.shares = model.shares.clone();
    view.stop_confirmation = model.confirm_stop.clone();
    view
}

/// Project host rows into a manage model without dropping per-row primary selection.
pub fn manage_model_from_shares(shares: Vec<OwnerShareView>) -> ManageSharesModel {
    ManageSharesModel {
        state: Some(if shares.is_empty() {
            super::manage_shares::ManageSharesState::Empty
        } else {
            super::manage_shares::ManageSharesState::Ready
        }),
        shares,
        ..Default::default()
    }
}
