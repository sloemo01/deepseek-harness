//! Transport folding for the Host operations used directly by the Cordis panel.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::events::{
    CordisDynamicPluginId, DynamicCordisStopReason, DynamicCordisStopResponse,
    DynamicCordisUndefineReceipt, SessionId,
};
use super::inventory::CordisActionResult;

/// Structured transport failure produced by the Remote layer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CordisRemoteError {
    pub code: String,
    pub message: String,
}

/// Folded Remote answer shape used by the client composition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CordisRemoteAnswer<T> {
    Ok { ok: bool, value: T },
    Err { ok: bool, error: CordisRemoteError },
}

impl<T> CordisRemoteAnswer<T> {
    pub fn ok(value: T) -> Self {
        Self::Ok { ok: true, value }
    }

    pub fn error(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Err {
            ok: false,
            error: CordisRemoteError {
                code: code.into(),
                message: message.into(),
            },
        }
    }
}

fn transport_failure(error: &CordisRemoteError) -> CordisActionResult {
    CordisActionResult::error(format!("{}: {}", error.code, error.message))
}

/// Fold one Stop response exactly as `stopFromPanel` is folded in the React
/// composition: stopping an already stopped plugin is idempotent success.
pub fn fold_stop_response(response: DynamicCordisStopResponse) -> CordisActionResult {
    match response {
        DynamicCordisStopResponse::Ok { .. } => CordisActionResult::ok(),
        DynamicCordisStopResponse::Err {
            reason: DynamicCordisStopReason::NotRunning,
            ..
        } => CordisActionResult::ok(),
        DynamicCordisStopResponse::Err { message, .. } => CordisActionResult::error(message),
    }
}

/// Fold the Remote answer around Stop.
pub fn fold_stop_answer(
    answer: CordisRemoteAnswer<DynamicCordisStopResponse>,
) -> CordisActionResult {
    match answer {
        CordisRemoteAnswer::Ok { value, .. } => fold_stop_response(value),
        CordisRemoteAnswer::Err { error, .. } => transport_failure(&error),
    }
}

/// Fold one Remove response exactly as `undefineFromPanel` is folded.
pub fn fold_remove_response(response: DynamicCordisUndefineReceipt) -> CordisActionResult {
    match response {
        DynamicCordisUndefineReceipt::Ok { .. } => CordisActionResult::ok(),
        DynamicCordisUndefineReceipt::Err { message, .. } => CordisActionResult::error(message),
    }
}

/// Fold the Remote answer around Remove.
pub fn fold_remove_answer(
    answer: CordisRemoteAnswer<DynamicCordisUndefineReceipt>,
) -> CordisActionResult {
    match answer {
        CordisRemoteAnswer::Ok { value, .. } => fold_remove_response(value),
        CordisRemoteAnswer::Err { error, .. } => transport_failure(&error),
    }
}

/// Fold the Remote answer around the inventory call. Transport failure text is
/// the exact `code: message` Error message the browser inventory receives.
pub fn fold_inventory_answer<T>(answer: CordisRemoteAnswer<T>) -> Result<T, String> {
    match answer {
        CordisRemoteAnswer::Ok { value, .. } => Ok(value),
        CordisRemoteAnswer::Err { error, .. } => Err(format!("{}: {}", error.code, error.message)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u098a::events::DynamicCordisUndefineReason;

    #[test]
    fn stop_not_running_is_idempotent() {
        assert!(
            fold_stop_response(DynamicCordisStopResponse::error(
                DynamicCordisStopReason::NotRunning,
                "not running",
            ))
            .is_ok()
        );
        assert!(
            !fold_stop_response(DynamicCordisStopResponse::error(
                DynamicCordisStopReason::PluginMissing,
                "missing",
            ))
            .is_ok()
        );
    }

    #[test]
    fn wire_failure_unions_do_not_collapse_into_success_variants() {
        let stop: DynamicCordisStopResponse = serde_json::from_str(
            r#"{"ok":false,"reason":"not-running","message":"already stopped"}"#,
        )
        .expect("stop wire shape");
        assert!(fold_stop_response(stop).is_ok());
        let receipt: DynamicCordisUndefineReceipt =
            serde_json::from_str(r#"{"ok":false,"reason":"plugin-missing","message":"missing"}"#)
                .expect("undefine wire shape");
        assert_eq!(
            fold_remove_response(receipt),
            CordisActionResult::error("missing")
        );
        assert_eq!(
            serde_json::to_string(&DynamicCordisUndefineReceipt::ok(true)).expect("serialize"),
            r#"{"ok":true,"wasRunning":true}"#
        );
    }

    #[test]
    fn remote_failure_uses_code_and_message() {
        let answer =
            CordisRemoteAnswer::<DynamicCordisUndefineReceipt>::error("boom", "socket closed");
        assert_eq!(
            fold_remove_answer(answer),
            CordisActionResult::error("boom: socket closed")
        );
        assert_eq!(
            DynamicCordisUndefineReceipt::error(
                DynamicCordisUndefineReason::PluginMissing,
                "missing"
            ),
            DynamicCordisUndefineReceipt::Err {
                ok: false,
                reason: DynamicCordisUndefineReason::PluginMissing,
                message: "missing".to_owned(),
            }
        );
    }
}

type StopAnswerFuture =
    dsh_prelude::futures::future::BoxFuture<'static, CordisRemoteAnswer<DynamicCordisStopResponse>>;
type RemoveAnswerFuture = dsh_prelude::futures::future::BoxFuture<
    'static,
    CordisRemoteAnswer<DynamicCordisUndefineReceipt>,
>;
type InventoryAnswerFuture = dsh_prelude::futures::future::BoxFuture<
    'static,
    CordisRemoteAnswer<Vec<super::inventory::CordisInventoryRow>>,
>;

/// Panel port assembled by folding the three Remote calls at the composition
/// boundary. Keeping this adapter inside the unit preserves the exact folding
/// rules while the typed Remote facade remains owned by the client-remote lane.
pub struct FoldingCordisPort {
    stop: Arc<dyn Fn(SessionId, CordisDynamicPluginId) -> StopAnswerFuture + Send + Sync>,
    remove: Arc<dyn Fn(SessionId, CordisDynamicPluginId) -> RemoveAnswerFuture + Send + Sync>,
    inventory: Arc<dyn Fn() -> InventoryAnswerFuture + Send + Sync>,
}

impl FoldingCordisPort {
    pub fn new(
        stop: Arc<dyn Fn(SessionId, CordisDynamicPluginId) -> StopAnswerFuture + Send + Sync>,
        remove: Arc<dyn Fn(SessionId, CordisDynamicPluginId) -> RemoveAnswerFuture + Send + Sync>,
        inventory: Arc<dyn Fn() -> InventoryAnswerFuture + Send + Sync>,
    ) -> Self {
        Self {
            stop,
            remove,
            inventory,
        }
    }
}

#[dsh_prelude::async_trait]
impl super::inventory::CordisDynamicPort for FoldingCordisPort {
    async fn stop(
        &self,
        session_id: SessionId,
        plugin_id: CordisDynamicPluginId,
    ) -> super::inventory::CordisActionResult {
        fold_stop_answer((self.stop)(session_id, plugin_id).await)
    }

    async fn remove(
        &self,
        session_id: SessionId,
        plugin_id: CordisDynamicPluginId,
    ) -> super::inventory::CordisActionResult {
        fold_remove_answer((self.remove)(session_id, plugin_id).await)
    }

    async fn inventory(
        &self,
    ) -> Result<Vec<super::inventory::CordisInventoryRow>, super::inventory::InventoryReadFailure>
    {
        fold_inventory_answer((self.inventory)().await)
            .map_err(super::inventory::InventoryReadFailure::message)
    }
}
