//! Platform-neutral card reading derivations mirrored from the row components.

use std::collections::HashMap;

use super::card_model::{CordisDefineCard, CordisRunCard, CordisToolState};
use super::events::{
    CordisDynamicPluginId, CordisRunActivity, CordisRunStatus, DynamicCordisLivePackage,
};
use super::inventory::CordisInventorySnapshot;
use super::run_card_index::{CordisRunCardPointer, CordisToolViewKey, cordis_tool_view_key};
use super::status::{CordisVisibleStatus, cordis_visible_status};

/// Read-only lifecycle readings of a definition card.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CardReading {
    Idle,
    ClientPending,
    Running,
    Removed,
}

impl CardReading {
    pub fn from_visible(status: CordisVisibleStatus) -> Self {
        match status {
            CordisVisibleStatus::Idle => Self::Idle,
            CordisVisibleStatus::ClientPending => Self::ClientPending,
            CordisVisibleStatus::Running => Self::Running,
        }
    }

    pub fn label_key(self) -> &'static str {
        match self {
            Self::Idle => "status.idle",
            Self::ClientPending => "status.clientPending",
            Self::Running => "status.running",
            Self::Removed => "status.removed",
        }
    }
}

/// Run-card lifecycle reading, including cross-card supersession.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RunReading {
    Idle,
    AwaitingApproval,
    Failed,
    ClientPending,
    Running,
    Removed,
    Superseded,
}

impl RunReading {
    pub fn label_key(self) -> &'static str {
        match self {
            Self::Idle => "status.idle",
            Self::AwaitingApproval => "status.awaitingApproval",
            Self::Failed => "status.failed",
            Self::ClientPending => "status.clientPending",
            Self::Running => "status.running",
            Self::Removed => "status.removed",
            Self::Superseded => "status.superseded",
        }
    }
}

/// Reading of a read-only Define card.
pub fn define_card_reading(
    card: &CordisDefineCard,
    inventory: &CordisInventorySnapshot,
    loaded: &[DynamicCordisLivePackage],
) -> CardReading {
    if card
        .plugin_id
        .as_ref()
        .is_some_and(|plugin| inventory.removed.contains(plugin))
    {
        return CardReading::Removed;
    }
    let row = card.plugin_id.as_ref().and_then(|plugin| {
        inventory
            .rows
            .iter()
            .find(|candidate| &candidate.plugin_id == plugin)
    });
    match (row, card.package_id.as_ref()) {
        (Some(row), Some(package_id)) => {
            CardReading::from_visible(cordis_visible_status(row, package_id, loaded))
        }
        _ => CardReading::Idle,
    }
}

/// Stable business-view key for a successful Run result, or `None` when any
/// activation identity needed for ownership is absent.
pub fn run_business_key(card: &CordisRunCard) -> Option<CordisToolViewKey> {
    if card.state != CordisToolState::Ok {
        return None;
    }
    Some(cordis_tool_view_key(
        card.plugin_id.as_ref()?,
        card.package_id.as_ref()?,
    ))
    .filter(|_| card.plugin_run_id.is_some() && card.seq.is_some())
}

/// Publishable ownership pointer for this card, matching the `useEffect` in the
/// React component. Repeated publication is idempotent through the store's seq rule.
pub fn run_card_pointer(card: &CordisRunCard, call_id: &str) -> Option<CordisRunCardPointer> {
    Some(CordisRunCardPointer {
        key: run_business_key(card)?,
        call_id: call_id.to_owned(),
        seq: card.seq?,
        plugin_run_id: card.plugin_run_id.clone()?,
    })
}

/// Derive the complete Run-card reading from inventory, supersession, page
/// activity, and exact activation diagnostics.
pub fn run_card_reading(
    card: &CordisRunCard,
    call_id: &str,
    inventory: &CordisInventorySnapshot,
    loaded: &[DynamicCordisLivePackage],
    latest: &HashMap<CordisToolViewKey, CordisRunCardPointer>,
    active_runs: &HashMap<CordisDynamicPluginId, CordisRunActivity>,
) -> RunReading {
    if card
        .plugin_id
        .as_ref()
        .is_some_and(|plugin| inventory.removed.contains(plugin))
    {
        return RunReading::Removed;
    }
    let key = run_business_key(card);
    let superseded = key
        .as_ref()
        .and_then(|key| latest.get(key))
        .is_some_and(|pointer| pointer.call_id != call_id && Some(pointer.seq) >= card.seq);
    if superseded {
        return RunReading::Superseded;
    }
    let row = card.plugin_id.as_ref().and_then(|plugin| {
        inventory
            .rows
            .iter()
            .find(|candidate| &candidate.plugin_id == plugin)
    });
    let attempt = card.plugin_run_id.as_ref().and_then(|run_id| {
        row.and_then(|row| row.latest_run.as_ref())
            .filter(|attempt| &attempt.plugin_run_id == run_id)
    });
    let activity = card
        .plugin_id
        .as_ref()
        .and_then(|plugin| active_runs.get(plugin));
    let awaiting_approval = attempt
        .is_some_and(|attempt| attempt.status == CordisRunStatus::AwaitingApproval)
        || match activity {
            Some(CordisRunActivity::AwaitingApproval {
                package_id, mode, ..
            }) => {
                card.package_id.as_ref() == Some(package_id)
                    && (card.mode.is_none() || card.mode == Some(*mode))
            }
            _ => false,
        };
    if awaiting_approval {
        return RunReading::AwaitingApproval;
    }
    if attempt.is_some_and(|attempt| attempt.status == CordisRunStatus::Failed) {
        return RunReading::Failed;
    }
    match (row, card.package_id.as_ref()) {
        (Some(row), Some(package_id)) => match cordis_visible_status(row, package_id, loaded) {
            CordisVisibleStatus::Idle => RunReading::Idle,
            CordisVisibleStatus::ClientPending => RunReading::ClientPending,
            CordisVisibleStatus::Running => RunReading::Running,
        },
        _ => RunReading::Idle,
    }
}

/// Failure message attached to the exact activation attempt shown by the card.
pub fn run_attempt_failure_message(
    card: &CordisRunCard,
    inventory: &CordisInventorySnapshot,
) -> Option<String> {
    let run_id = card.plugin_run_id.as_ref()?;
    inventory
        .rows
        .iter()
        .find(|row| Some(&row.plugin_id) == card.plugin_id.as_ref())
        .and_then(|row| row.latest_run.as_ref())
        .filter(|attempt| &attempt.plugin_run_id == run_id)
        .and_then(|attempt| attempt.error.as_ref())
        .map(|error| error.message.clone())
}
