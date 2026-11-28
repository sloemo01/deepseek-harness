//! Application-selected forwarded Host events.
//!
//! This is the Rust value projection of `packages/api/remotes/src/remote-events.ts`.
//! Event names, modes, and order are wire/consumer-visible and must not be
//! reordered: the same list drives Host listener registration and the legal
//! Client subscription keys.

/// Dispatch mode declared by one allowlist entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ForwardedEventMode {
    /// Fire-and-forget Cordis notification.
    Emit,
    /// Scoped Cordis waterfall whose first Client result wins.
    Waterfall,
}

/// Resource extraction shape declared for an `emit` entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ForwardedEventResource {
    /// `resources: { session: (sessionId) => sessionId }`.
    SessionIdentity,
    /// `resources: { session: (summary) => summary.sessionId }`.
    SessionSummary,
}

/// One immutable allowlist entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ForwardedEventEntry {
    /// Original Host event name; forwarding never renames it.
    pub event: &'static str,
    /// Host dispatch strategy and Client listener shape.
    pub mode: ForwardedEventMode,
    /// Declared resource reader shape. Absence touches the built-in global resource.
    pub resource: Option<ForwardedEventResource>,
}

const fn emit(event: &'static str) -> ForwardedEventEntry {
    ForwardedEventEntry {
        event,
        mode: ForwardedEventMode::Emit,
        resource: None,
    }
}

const fn emit_session(
    event: &'static str,
    resource: ForwardedEventResource,
) -> ForwardedEventEntry {
    ForwardedEventEntry {
        event,
        mode: ForwardedEventMode::Emit,
        resource: Some(resource),
    }
}

const fn waterfall(event: &'static str) -> ForwardedEventEntry {
    ForwardedEventEntry {
        event,
        mode: ForwardedEventMode::Waterfall,
        resource: None,
    }
}

use ForwardedEventResource::{SessionIdentity, SessionSummary};

/// Host events this application forwards without renaming, in oracle order.
pub static API_REMOTE_FORWARDED_EVENTS: &[ForwardedEventEntry] = &[
    emit("agent-preset/selected"),
    waterfall("approval/request"),
    emit_session("api-session/activity", SessionIdentity),
    emit_session("api-session/added", SessionSummary),
    emit_session("api-session/error", SessionIdentity),
    emit_session("api-session/removed", SessionIdentity),
    emit_session("api-session/status", SessionIdentity),
    emit("commands/change"),
    emit("deepseek-account/session-expired"),
    emit("deepseek-account/model-sign-in-required"),
    emit("credentials/record-updated"),
    emit("credentials/reference-updated"),
    emit("goal/activation-changed"),
    emit("cordis/request-run"),
    emit("cordis/request-run-resolved"),
    emit("cordis/dynamic-package"),
    emit("cordis/dynamic-retract"),
    emit("cordis/inspect-query"),
    emit("cordis/inspect-query-resolved"),
    emit("llm/adapters-updated"),
    emit("llm/models-updated"),
    emit("permission-presets/catalog-changed"),
    emit("plugin-manager/changed"),
    emit("plugin-manager/install-log"),
    emit("plugin-manager/install-state"),
    emit("plugin-manager/update-state"),
    emit("plugin-market/changed"),
    emit("settings/document-updated"),
    emit("schedule/changed"),
    waterfall("user-questions/request"),
    emit("web/providers-changed"),
];

/// Closed projection of the allowlist, equivalent to the TypeScript union type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ApiRemoteForwardedEvent {
    AgentPresetSelected,
    ApprovalRequest,
    ApiSessionActivity,
    ApiSessionAdded,
    ApiSessionError,
    ApiSessionRemoved,
    ApiSessionStatus,
    CommandsChange,
    DeepseekAccountSessionExpired,
    DeepseekAccountModelSignInRequired,
    CredentialsRecordUpdated,
    CredentialsReferenceUpdated,
    GoalActivationChanged,
    CordisRequestRun,
    CordisRequestRunResolved,
    CordisDynamicPackage,
    CordisDynamicRetract,
    CordisInspectQuery,
    CordisInspectQueryResolved,
    LlmAdaptersUpdated,
    LlmModelsUpdated,
    PermissionPresetsCatalogChanged,
    PluginManagerChanged,
    PluginManagerInstallLog,
    PluginManagerInstallState,
    PluginManagerUpdateState,
    PluginMarketChanged,
    SettingsDocumentUpdated,
    ScheduleChanged,
    UserQuestionsRequest,
    WebProvidersChanged,
}

impl ApiRemoteForwardedEvent {
    /// The exact wire/event spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AgentPresetSelected => "agent-preset/selected",
            Self::ApprovalRequest => "approval/request",
            Self::ApiSessionActivity => "api-session/activity",
            Self::ApiSessionAdded => "api-session/added",
            Self::ApiSessionError => "api-session/error",
            Self::ApiSessionRemoved => "api-session/removed",
            Self::ApiSessionStatus => "api-session/status",
            Self::CommandsChange => "commands/change",
            Self::DeepseekAccountSessionExpired => "deepseek-account/session-expired",
            Self::DeepseekAccountModelSignInRequired => "deepseek-account/model-sign-in-required",
            Self::CredentialsRecordUpdated => "credentials/record-updated",
            Self::CredentialsReferenceUpdated => "credentials/reference-updated",
            Self::GoalActivationChanged => "goal/activation-changed",
            Self::CordisRequestRun => "cordis/request-run",
            Self::CordisRequestRunResolved => "cordis/request-run-resolved",
            Self::CordisDynamicPackage => "cordis/dynamic-package",
            Self::CordisDynamicRetract => "cordis/dynamic-retract",
            Self::CordisInspectQuery => "cordis/inspect-query",
            Self::CordisInspectQueryResolved => "cordis/inspect-query-resolved",
            Self::LlmAdaptersUpdated => "llm/adapters-updated",
            Self::LlmModelsUpdated => "llm/models-updated",
            Self::PermissionPresetsCatalogChanged => "permission-presets/catalog-changed",
            Self::PluginManagerChanged => "plugin-manager/changed",
            Self::PluginManagerInstallLog => "plugin-manager/install-log",
            Self::PluginManagerInstallState => "plugin-manager/install-state",
            Self::PluginManagerUpdateState => "plugin-manager/update-state",
            Self::PluginMarketChanged => "plugin-market/changed",
            Self::SettingsDocumentUpdated => "settings/document-updated",
            Self::ScheduleChanged => "schedule/changed",
            Self::UserQuestionsRequest => "user-questions/request",
            Self::WebProvidersChanged => "web/providers-changed",
        }
    }

    /// Parse an exact wire/event spelling.
    pub fn from_str_exact(event: &str) -> Option<Self> {
        API_REMOTE_FORWARDED_EVENTS
            .iter()
            .position(|entry| entry.event == event)
            .map(|index| Self::ALL[index])
    }

    /// Declared dispatch mode.
    pub fn mode(self) -> ForwardedEventMode {
        API_REMOTE_FORWARDED_EVENTS
            .iter()
            .find(|entry| entry.event == self.as_str())
            .expect("every projection variant is in the allowlist")
            .mode
    }

    /// All variants in allowlist order.
    pub const ALL: [Self; 31] = [
        Self::AgentPresetSelected,
        Self::ApprovalRequest,
        Self::ApiSessionActivity,
        Self::ApiSessionAdded,
        Self::ApiSessionError,
        Self::ApiSessionRemoved,
        Self::ApiSessionStatus,
        Self::CommandsChange,
        Self::DeepseekAccountSessionExpired,
        Self::DeepseekAccountModelSignInRequired,
        Self::CredentialsRecordUpdated,
        Self::CredentialsReferenceUpdated,
        Self::GoalActivationChanged,
        Self::CordisRequestRun,
        Self::CordisRequestRunResolved,
        Self::CordisDynamicPackage,
        Self::CordisDynamicRetract,
        Self::CordisInspectQuery,
        Self::CordisInspectQueryResolved,
        Self::LlmAdaptersUpdated,
        Self::LlmModelsUpdated,
        Self::PermissionPresetsCatalogChanged,
        Self::PluginManagerChanged,
        Self::PluginManagerInstallLog,
        Self::PluginManagerInstallState,
        Self::PluginManagerUpdateState,
        Self::PluginMarketChanged,
        Self::SettingsDocumentUpdated,
        Self::ScheduleChanged,
        Self::UserQuestionsRequest,
        Self::WebProvidersChanged,
    ];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_and_value_allowlist_are_in_the_same_order() {
        assert_eq!(
            ApiRemoteForwardedEvent::ALL.len(),
            API_REMOTE_FORWARDED_EVENTS.len()
        );
        for (variant, entry) in ApiRemoteForwardedEvent::ALL
            .iter()
            .zip(API_REMOTE_FORWARDED_EVENTS)
        {
            assert_eq!(variant.as_str(), entry.event);
            assert_eq!(
                ApiRemoteForwardedEvent::from_str_exact(entry.event),
                Some(*variant)
            );
        }
        assert_eq!(API_REMOTE_FORWARDED_EVENTS.len(), 31);
    }
}
