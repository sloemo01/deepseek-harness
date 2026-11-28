//! Migration unit `u012a`: shell update dialog presentation and the embedded
//! mandatory-update frame bridge.

mod assets;
mod mandatory_frame;
mod update_dialog;

pub use assets::{
    UPDATE_CLOSE_ASSET, UPDATE_CLOSE_SVG, UPDATE_SPINNER_ASSET, UPDATE_SPINNER_SVG,
    UpdateDialogAssets,
};
pub use mandatory_frame::{
    MANDATORY_ACTION_MESSAGE, MANDATORY_CONNECT_MESSAGE, MANDATORY_FRAME_ORIGIN,
    MANDATORY_RESULT_MESSAGE, MANDATORY_STATE_MESSAGE, MandatoryActionError,
    MandatoryActionPostError, MandatoryActionRequest, MandatoryActionResult, MandatoryConnectProof,
    MandatoryFramePort, MandatoryUpdateAction, MandatoryUpdateFrame,
};
pub use update_dialog::{
    UpdateDialog, UpdateDialogApplyOutcome, UpdateDialogInteraction, UpdateDialogResponse,
    UpdateDialogView,
};
