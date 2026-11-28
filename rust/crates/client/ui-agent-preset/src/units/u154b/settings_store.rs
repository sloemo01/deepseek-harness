//! Roster store shared by the display surfaces (`settings-store.ts`).
//!
//! Options come from one `agentPresets.list` call. Writes target the settings
//! namespace field the Host resolves at session creation; the management
//! section is the surface that writes it.

use std::rc::Rc;

use dsh_ui_prelude::serde_json::json;

use super::display::is_built_in_preset;
use super::remote::{AgentPresetsRemote, SettingsRemote};
use super::store::SnapshotStore;
use super::types::{AgentPresetOption, AgentPresetRoster, AgentPresetRow, INVOCATION_UNAVAILABLE};

/// The agent-preset settings namespace on the Host wire.
pub const AGENT_PRESET_SETTINGS_NS: &str = "agent-preset-registry";

/// Persist one preset as the default for sessions created later
/// (`{ selectedDefault: id }` in [`AGENT_PRESET_SETTINGS_NS`]).
///
/// `expected_revision` fences an automatic correction based on an earlier
/// settings read. Returns the failure message, or `None` once the write landed.
pub async fn write_default_preset(
    settings: &dyn SettingsRemote,
    id: &str,
    expected_revision: Option<u64>,
) -> Option<String> {
    match settings
        .update(
            AGENT_PRESET_SETTINGS_NS,
            json!({ "selectedDefault": id }),
            expected_revision,
        )
        .await
    {
        Ok(_) => None,
        Err(error) => Some(error.message),
    }
}

/// Whether a shipped preset requires the Coding Tools preference: only the
/// built-in (unnamed) `ptc` and `minimal`; named overrides keep their own behavior.
pub fn requires_coding_tools(id: &str, name: Option<&str>) -> bool {
    is_built_in_preset(id, name) && (id == "ptc" || id == "minimal")
}

/// Read the roster, turning a refusal into the message every surface shows.
///
/// Agent presets are optional: without that service every session uses the
/// Host composition, so `gateway/invocation-unavailable` reads as an empty roster.
pub async fn read_roster(remote: &dyn AgentPresetsRemote) -> Result<AgentPresetRoster, String> {
    match remote.list().await {
        Ok(roster) => Ok(roster),
        Err(error) if error.code == INVOCATION_UNAVAILABLE => Ok(AgentPresetRoster::default()),
        Err(error) => Err(error.message),
    }
}

/// The roster entries as the pickers render them: healthy presets only, in
/// roster order. A broken preset cannot compose a session.
pub fn preset_options(presets: &[AgentPresetRow]) -> Vec<AgentPresetOption> {
    presets
        .iter()
        .filter(|preset| preset.broken.is_none())
        .map(|preset| AgentPresetOption {
            id: preset.id.clone(),
            name: preset.name.clone(),
            description: preset.description.clone(),
        })
        .collect()
}

/// Status of the display roster.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RosterStatus {
    Idle,
    Loading,
    Ready,
    /// The deployment composes no presets; surfaces render nothing.
    Unavailable,
    Error,
}

/// Agent-preset roster snapshot for the display surfaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentPresetSettingsState {
    pub status: RosterStatus,
    pub error: Option<String>,
    pub options: Vec<AgentPresetOption>,
}

impl Default for AgentPresetSettingsState {
    fn default() -> Self {
        Self {
            status: RosterStatus::Idle,
            error: None,
            options: Vec::new(),
        }
    }
}

/// Reads the roster for the surfaces that only display it (header label,
/// Add-plugin menu item).
#[derive(Clone)]
pub struct AgentPresetSettingsController {
    /// Roster snapshot the renderer subscribes to.
    pub store: SnapshotStore<AgentPresetSettingsState>,
    remote: Rc<dyn AgentPresetsRemote>,
}

impl AgentPresetSettingsController {
    /// A controller over `remote.agentPresets`.
    pub fn new(remote: Rc<dyn AgentPresetsRemote>) -> Self {
        Self {
            store: SnapshotStore::new(AgentPresetSettingsState::default()),
            remote,
        }
    }

    /// Load the roster. A load while one is in flight returns immediately;
    /// an empty roster reports `Unavailable`, not a failure.
    pub async fn load(&self) {
        if self.store.snapshot().status == RosterStatus::Loading {
            return;
        }
        self.store.update(|s| {
            s.status = RosterStatus::Loading;
            s.error = None;
        });
        let presets = match read_roster(&*self.remote).await {
            Ok(roster) => roster.presets,
            Err(error) => {
                self.store.update(|s| {
                    s.status = RosterStatus::Error;
                    s.error = Some(error);
                });
                return;
            }
        };
        if presets.is_empty() {
            self.store.update(|s| {
                s.status = RosterStatus::Unavailable;
                s.options = Vec::new();
            });
            return;
        }
        self.store.update(|s| {
            s.status = RosterStatus::Ready;
            s.error = None;
            s.options = preset_options(&presets);
        });
    }
}
