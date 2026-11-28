//! Narrow facades over `ctx.remote.agentPresets` and `ctx.remote.settings`.

use dsh_ui_prelude::async_trait;
use dsh_ui_prelude::serde_json::Value;

use super::types::{AgentPresetDocument, AgentPresetRoster, RemoteResult, SessionId};

/// `remote.agentPresets`: roster, composition read, and blank-session selection.
#[async_trait(?Send)]
pub trait AgentPresetsRemote {
    /// `agentPresets.list()`.
    async fn list(&self) -> RemoteResult<AgentPresetRoster>;
    /// `agentPresets.read(id)`.
    async fn read(&self, id: &str) -> RemoteResult<AgentPresetDocument>;
    /// `agentPresets.select(sessionId, agentPreset)`; resolves to the preset the
    /// Host settled on.
    async fn select(&self, session_id: &SessionId, agent_preset: &str) -> RemoteResult<String>;
}

/// `remote.settings`: one atomic namespace patch.
#[async_trait(?Send)]
pub trait SettingsRemote {
    /// `settings.update(namespace, patch, expectedRevision)`.
    async fn update(
        &self,
        namespace: &str,
        patch: Value,
        expected_revision: Option<u64>,
    ) -> RemoteResult<Value>;
}
