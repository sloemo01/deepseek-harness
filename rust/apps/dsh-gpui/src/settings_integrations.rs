//! Host Remote adapters for settings-owned feature controllers.
//!
//! These adapters preserve generated wire arguments and Remote error
//! codes/details. Secret values are never represented here; credential writes
//! and redacted account/model metadata use the owning endpoints directly.

use std::rc::Rc;

use async_trait::async_trait;
use dsh_client_ui_agent_preset::units::u154b::remote::{
    AgentPresetsRemote, SettingsRemote as AgentPresetSettingsRemote,
};
use dsh_client_ui_agent_preset::units::u154b::types::{
    AgentPresetDocument, AgentPresetRoster, RemoteError,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::{HostBridge, HostRpcError};

fn remote_error(error: HostRpcError) -> RemoteError {
    RemoteError {
        code: error.code,
        message: error.message,
        details: error.details,
    }
}

fn wire_result_invalid(message: impl Into<String>) -> RemoteError {
    RemoteError {
        code: "gateway/result-invalid".into(),
        message: message.into(),
        details: json!({}),
    }
}

fn decode<T: DeserializeOwned>(value: Value, method: &str) -> Result<T, RemoteError> {
    serde_json::from_value(value).map_err(|error| RemoteError {
        code: "gateway/result-invalid".into(),
        message: format!("{method} returned an invalid result: {error}"),
        details: json!({}),
    })
}

/// `remote.agentPresets` over the authenticated object-shaped Host transport.
#[derive(Clone)]
pub(crate) struct NativeAgentPresetsRemote {
    bridge: HostBridge,
}

impl NativeAgentPresetsRemote {
    pub(crate) fn new(bridge: HostBridge) -> Rc<Self> {
        Rc::new(Self { bridge })
    }

    async fn call<T: DeserializeOwned>(
        &self,
        method: &'static str,
        args: Value,
    ) -> Result<T, RemoteError> {
        let value = self
            .bridge
            .rpc_local_object(method, args)
            .await
            .map_err(remote_error)?;
        decode(value, method)
    }
}

#[async_trait(?Send)]
impl AgentPresetsRemote for NativeAgentPresetsRemote {
    async fn list(&self) -> Result<AgentPresetRoster, RemoteError> {
        let roster: AgentPresetRoster = self.call("agentPresets/list", json!({})).await?;
        if roster.presets.len() > 256 {
            return Err(wire_result_invalid(
                "agentPresets/list exceeded the shell roster memory budget",
            ));
        }
        if roster.presets.iter().any(|row| {
            row.id.len() > 512
                || row.name.as_ref().is_some_and(|text| text.len() > 4096)
                || row
                    .description
                    .as_ref()
                    .is_some_and(|text| text.len() > 8192)
                || row.broken.as_ref().is_some_and(|text| text.len() > 8192)
        }) {
            return Err(wire_result_invalid(
                "agentPresets/list exceeded the shell text memory budget",
            ));
        }
        Ok(roster)
    }

    async fn read(&self, id: &str) -> Result<AgentPresetDocument, RemoteError> {
        let document: AgentPresetDocument = self
            .call("agentPresets/read", json!({ "agentPreset": id }))
            .await?;
        if document.content.len() > 256 * 1024 {
            return Err(wire_result_invalid(
                "agentPresets/read exceeded the shell composition memory budget",
            ));
        }
        Ok(document)
    }

    async fn select(
        &self,
        session_id: &dsh_client_ui_agent_preset::units::u154b::types::SessionId,
        agent_preset: &str,
    ) -> Result<String, RemoteError> {
        self.call(
            "agentPresets/select",
            json!({ "agent": session_id.as_str(), "agentPreset": agent_preset }),
        )
        .await
    }
}

/// `remote.settings.update` for the preset registry. The generated wire is an
/// object; `expectedRevision` is omitted only when unfenced.
#[derive(Clone)]
pub(crate) struct NativeSettingsUpdateRemote {
    bridge: HostBridge,
}

impl NativeSettingsUpdateRemote {
    pub(crate) fn new(bridge: HostBridge) -> Rc<Self> {
        Rc::new(Self { bridge })
    }
}

#[async_trait(?Send)]
impl AgentPresetSettingsRemote for NativeSettingsUpdateRemote {
    async fn update(
        &self,
        namespace: &str,
        patch: Value,
        expected_revision: Option<u64>,
    ) -> Result<Value, RemoteError> {
        let mut args = json!({ "ns": namespace, "patch": patch });
        if let Some(revision) = expected_revision {
            args["expectedRevision"] = json!(revision);
        }
        let value = self
            .bridge
            .rpc_local_object("settings/update", args)
            .await
            .map_err(remote_error)?;
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_error_preserves_code_message_and_details() {
        let error = remote_error(HostRpcError {
            code: "settings/conflict".into(),
            message: "revision changed".into(),
            details: json!({"ns":"agent-preset-registry","expected":7,"actual":8}),
        });
        assert_eq!(error.code, "settings/conflict");
        assert_eq!(error.message, "revision changed");
        assert_eq!(error.details["actual"], 8);
    }
}
