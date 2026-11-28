//! Why each Remote endpoint may be called on a share viewer's behalf.
//!
//! LiveShare refuses by default. This table is the single classification source:
//! `reader-*` entries are decided by the share-viewer policy, `always-allowed`
//! bypasses policy, `plugin-offered` requires a live plugin declaration plus the
//! owner's selection, and `owner-only` is never exposed.

use std::collections::BTreeSet;

/// Why one Remote endpoint may be called on a share viewer's behalf.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ViewerEndpointClass {
    ReaderGlobalRead,
    ReaderSessionRead,
    ReaderWorkspaceRead,
    ReaderSessionInput,
    ReaderFork,
    ReaderChildRename,
    AlwaysAllowed,
    PluginOffered,
    OwnerOnly,
}

impl ViewerEndpointClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReaderGlobalRead => "reader-global-read",
            Self::ReaderSessionRead => "reader-session-read",
            Self::ReaderWorkspaceRead => "reader-workspace-read",
            Self::ReaderSessionInput => "reader-session-input",
            Self::ReaderFork => "reader-fork",
            Self::ReaderChildRename => "reader-child-rename",
            Self::AlwaysAllowed => "always-allowed",
            Self::PluginOffered => "plugin-offered",
            Self::OwnerOnly => "owner-only",
        }
    }

    pub fn is_reader(self) -> bool {
        self.as_str().starts_with("reader-")
    }
}

/// Classify one endpoint. An unknown endpoint is owner-only by absence from the
/// table rather than accidentally exposed.
pub fn viewer_endpoint_class(endpoint: &str) -> ViewerEndpointClass {
    match endpoint {
        "llm/listConfigurableProviders" => ViewerEndpointClass::ReaderGlobalRead,
        "llm/listProviders" => ViewerEndpointClass::ReaderGlobalRead,
        "session/canOpenWorkspacePath" => ViewerEndpointClass::ReaderGlobalRead,
        "session/modelCatalog" => ViewerEndpointClass::ReaderGlobalRead,
        "pluginEvents/follow" => ViewerEndpointClass::ReaderGlobalRead,
        "productAnalytics/enabled" => ViewerEndpointClass::ReaderGlobalRead,
        "productAnalytics/report" => ViewerEndpointClass::ReaderGlobalRead,
        "productAnalytics/watchPolicy" => ViewerEndpointClass::ReaderGlobalRead,
        "speech/cancelPreparation" => ViewerEndpointClass::ReaderGlobalRead,
        "speech/catalog" => ViewerEndpointClass::ReaderGlobalRead,
        "speech/follow" => ViewerEndpointClass::ReaderGlobalRead,
        "speech/prepare" => ViewerEndpointClass::ReaderGlobalRead,
        "speech/transcribe" => ViewerEndpointClass::ReaderGlobalRead,
        "commands/list" => ViewerEndpointClass::ReaderSessionRead,
        "fileReferences/list" => ViewerEndpointClass::ReaderSessionRead,
        "fileUploads/upload" => ViewerEndpointClass::ReaderSessionRead,
        "session/control" => ViewerEndpointClass::ReaderSessionRead,
        "session/list" => ViewerEndpointClass::ReaderSessionRead,
        "goals/get" => ViewerEndpointClass::ReaderSessionRead,
        "goals/edit" => ViewerEndpointClass::ReaderSessionRead,
        "goals/clear" => ViewerEndpointClass::ReaderSessionRead,
        "goals/complete" => ViewerEndpointClass::ReaderSessionRead,
        "goals/create" => ViewerEndpointClass::ReaderSessionRead,
        "goals/pause" => ViewerEndpointClass::ReaderSessionRead,
        "goals/resume" => ViewerEndpointClass::ReaderSessionRead,
        "job/list" => ViewerEndpointClass::ReaderSessionRead,
        "job/follow" => ViewerEndpointClass::ReaderSessionRead,
        "sessionReferenceResolver/candidates" => ViewerEndpointClass::ReaderSessionRead,
        "userQuestions/answer" => ViewerEndpointClass::ReaderSessionRead,
        "userQuestions/attachWait" => ViewerEndpointClass::ReaderSessionRead,
        "session/attachment" => ViewerEndpointClass::ReaderSessionRead,
        "session/follow" => ViewerEndpointClass::ReaderSessionRead,
        "session/page" => ViewerEndpointClass::ReaderSessionRead,
        "session/projections" => ViewerEndpointClass::ReaderSessionRead,
        "skills/list" => ViewerEndpointClass::ReaderSessionRead,
        "session/events" => ViewerEndpointClass::ReaderSessionRead,
        "session/observeEvent" => ViewerEndpointClass::ReaderSessionRead,
        "session/observeProjections" => ViewerEndpointClass::ReaderSessionRead,
        "session/observeState" => ViewerEndpointClass::ReaderSessionRead,
        "session/state" => ViewerEndpointClass::ReaderSessionRead,
        "session/wait" => ViewerEndpointClass::ReaderSessionRead,
        "toolResults/watch" => ViewerEndpointClass::ReaderSessionRead,
        "workspace/follow" => ViewerEndpointClass::ReaderWorkspaceRead,
        "session/prompt" => ViewerEndpointClass::ReaderSessionInput,
        "session/cancel" => ViewerEndpointClass::ReaderSessionInput,
        "session/fork" => ViewerEndpointClass::ReaderFork,
        "session/rename" => ViewerEndpointClass::ReaderChildRename,
        "remoteAccess/follow" => ViewerEndpointClass::AlwaysAllowed,
        "account/cancelSignIn" => ViewerEndpointClass::OwnerOnly,
        "account/getBalance" => ViewerEndpointClass::OwnerOnly,
        "account/getProfile" => ViewerEndpointClass::OwnerOnly,
        "account/getState" => ViewerEndpointClass::OwnerOnly,
        "account/getNotificationContent" => ViewerEndpointClass::OwnerOnly,
        "account/getNotifications" => ViewerEndpointClass::OwnerOnly,
        "account/reportNotificationEvent" => ViewerEndpointClass::OwnerOnly,
        "account/hasRunningAccountTasks" => ViewerEndpointClass::OwnerOnly,
        "account/signOut" => ViewerEndpointClass::OwnerOnly,
        "account/startSignIn" => ViewerEndpointClass::OwnerOnly,
        "account/watch" => ViewerEndpointClass::OwnerOnly,
        "account/watchExpiry" => ViewerEndpointClass::OwnerOnly,
        "commands/execute" => ViewerEndpointClass::OwnerOnly,
        "job/kill" => ViewerEndpointClass::OwnerOnly,
        "session/create" => ViewerEndpointClass::OwnerOnly,
        "session/initializeDefaultModel" => ViewerEndpointClass::OwnerOnly,
        "session/openWorkspacePath" => ViewerEndpointClass::OwnerOnly,
        "session/search" => ViewerEndpointClass::OwnerOnly,
        "session/selectModel" => ViewerEndpointClass::OwnerOnly,
        "session/updateQueue" => ViewerEndpointClass::OwnerOnly,
        "session/workspacePathApplications" => ViewerEndpointClass::OwnerOnly,
        "sessionStatus/follow" => ViewerEndpointClass::OwnerOnly,
        "sessionStatus/mark" => ViewerEndpointClass::OwnerOnly,
        "credentials/describe" => ViewerEndpointClass::OwnerOnly,
        "credentials/set" => ViewerEndpointClass::OwnerOnly,
        "credentials/unset" => ViewerEndpointClass::OwnerOnly,
        "settings/describe" => ViewerEndpointClass::OwnerOnly,
        "settings/mutate" => ViewerEndpointClass::OwnerOnly,
        "settings/openSettingsDocument" => ViewerEndpointClass::OwnerOnly,
        "settings/replace" => ViewerEndpointClass::OwnerOnly,
        "settings/update" => ViewerEndpointClass::OwnerOnly,
        "terminal/attach" => ViewerEndpointClass::OwnerOnly,
        "terminal/close" => ViewerEndpointClass::OwnerOnly,
        "terminal/create" => ViewerEndpointClass::OwnerOnly,
        "terminal/environment" => ViewerEndpointClass::OwnerOnly,
        "terminal/list" => ViewerEndpointClass::OwnerOnly,
        "terminal/rename" => ViewerEndpointClass::OwnerOnly,
        "terminal/retain" => ViewerEndpointClass::OwnerOnly,
        "terminal/shells" => ViewerEndpointClass::OwnerOnly,
        "terminal/watch" => ViewerEndpointClass::OwnerOnly,
        "directoryPicker/createDirectory" => ViewerEndpointClass::OwnerOnly,
        "directoryPicker/list" => ViewerEndpointClass::OwnerOnly,
        "directoryPicker/pick" => ViewerEndpointClass::OwnerOnly,
        "workspace/archiveSession" => ViewerEndpointClass::OwnerOnly,
        "workspace/create" => ViewerEndpointClass::OwnerOnly,
        "workspace/delete" => ViewerEndpointClass::OwnerOnly,
        "workspace/initializeDefault" => ViewerEndpointClass::OwnerOnly,
        "workspace/insertBefore" => ViewerEndpointClass::OwnerOnly,
        "workspace/insertSessionBefore" => ViewerEndpointClass::OwnerOnly,
        "workspace/pinSession" => ViewerEndpointClass::OwnerOnly,
        "workspace/rename" => ViewerEndpointClass::OwnerOnly,
        "workspace/unarchiveSession" => ViewerEndpointClass::OwnerOnly,
        "workspace/unpinSession" => ViewerEndpointClass::OwnerOnly,
        "workspaceFiles/changes" => ViewerEndpointClass::OwnerOnly,
        "workspaceFiles/list" => ViewerEndpointClass::OwnerOnly,
        "workspaceFiles/read" => ViewerEndpointClass::OwnerOnly,
        "workspaceFiles/readBytes" => ViewerEndpointClass::OwnerOnly,
        "workspaceFiles/search" => ViewerEndpointClass::OwnerOnly,
        "workspaceFiles/stat" => ViewerEndpointClass::OwnerOnly,
        "pluginManager/cancelInstall" => ViewerEndpointClass::OwnerOnly,
        "pluginManager/inspect" => ViewerEndpointClass::OwnerOnly,
        "pluginManager/installBundle" => ViewerEndpointClass::OwnerOnly,
        "pluginManager/listBundles" => ViewerEndpointClass::OwnerOnly,
        "pluginManager/listPlugins" => ViewerEndpointClass::OwnerOnly,
        "pluginManager/listVersionExemptions" => ViewerEndpointClass::OwnerOnly,
        "pluginManager/listVersions" => ViewerEndpointClass::OwnerOnly,
        "pluginManager/readBundleDetail" => ViewerEndpointClass::OwnerOnly,
        "pluginManager/registries" => ViewerEndpointClass::OwnerOnly,
        "pluginManager/removeBundle" => ViewerEndpointClass::OwnerOnly,
        "pluginManager/setBundleEnabled" => ViewerEndpointClass::OwnerOnly,
        "pluginManager/setPluginEnabled" => ViewerEndpointClass::OwnerOnly,
        "pluginManager/setVersionExemption" => ViewerEndpointClass::OwnerOnly,
        "pluginManager/updateBundle" => ViewerEndpointClass::OwnerOnly,
        "pluginManager/waitForInstall" => ViewerEndpointClass::OwnerOnly,
        "pluginMarket/listIndexes" => ViewerEndpointClass::OwnerOnly,
        "pluginMarket/readEntryDetail" => ViewerEndpointClass::OwnerOnly,
        "pluginMarket/search" => ViewerEndpointClass::OwnerOnly,
        "pluginMarket/setIndexes" => ViewerEndpointClass::OwnerOnly,
        "pluginRegistryProbe/fastest" => ViewerEndpointClass::OwnerOnly,
        "actionCards/act" => ViewerEndpointClass::OwnerOnly,
        "pluginRecommendations/describe" => ViewerEndpointClass::OwnerOnly,
        "connectorAccounts/cancel" => ViewerEndpointClass::OwnerOnly,
        "connectorAccounts/start" => ViewerEndpointClass::OwnerOnly,
        "connectorAccounts/watch" => ViewerEndpointClass::OwnerOnly,
        "officeKit/generation" => ViewerEndpointClass::OwnerOnly,
        "officeKit/render" => ViewerEndpointClass::OwnerOnly,
        "speech/configure" => ViewerEndpointClass::OwnerOnly,
        "claudeCodeMods/pressBand" => ViewerEndpointClass::OwnerOnly,
        "claudeCodeMods/watchBand" => ViewerEndpointClass::OwnerOnly,
        "cotTranslation/limits" => ViewerEndpointClass::OwnerOnly,
        "cotTranslation/translate" => ViewerEndpointClass::OwnerOnly,
        "cuaAccess/applicationIcons" => ViewerEndpointClass::OwnerOnly,
        "cuaAccess/applications" => ViewerEndpointClass::OwnerOnly,
        "cuaAccess/enablePersistentPtc" => ViewerEndpointClass::OwnerOnly,
        "cuaAccess/openSettings" => ViewerEndpointClass::OwnerOnly,
        "cuaAccess/ptcConfiguration" => ViewerEndpointClass::OwnerOnly,
        "cuaAccess/requestPermission" => ViewerEndpointClass::OwnerOnly,
        "cuaAccess/retryApproval" => ViewerEndpointClass::OwnerOnly,
        "cuaAccess/revoke" => ViewerEndpointClass::OwnerOnly,
        "cuaAccess/systemStatus" => ViewerEndpointClass::OwnerOnly,
        "dynamicCordisRunner/getClientCode" => ViewerEndpointClass::OwnerOnly,
        "dynamicCordisRunner/inventory" => ViewerEndpointClass::OwnerOnly,
        "dynamicCordisRunner/invoke" => ViewerEndpointClass::OwnerOnly,
        "dynamicCordisRunner/reportClientGuardFailure" => ViewerEndpointClass::OwnerOnly,
        "dynamicCordisRunner/reportRenderFailure" => ViewerEndpointClass::OwnerOnly,
        "dynamicCordisRunner/resolveInspectQuery" => ViewerEndpointClass::OwnerOnly,
        "dynamicCordisRunner/resolveRequestRun" => ViewerEndpointClass::OwnerOnly,
        "dynamicCordisRunner/runHostHalf" => ViewerEndpointClass::OwnerOnly,
        "dynamicCordisRunner/settleUserRun" => ViewerEndpointClass::OwnerOnly,
        "dynamicCordisRunner/stopFromPanel" => ViewerEndpointClass::OwnerOnly,
        "dynamicCordisRunner/syncInspectManifest" => ViewerEndpointClass::OwnerOnly,
        "dynamicCordisRunner/undefineFromPanel" => ViewerEndpointClass::OwnerOnly,
        "sessionFeedback/record" => ViewerEndpointClass::OwnerOnly,
        "messageFeedback/delete" => ViewerEndpointClass::OwnerOnly,
        "messageFeedback/list" => ViewerEndpointClass::OwnerOnly,
        "messageFeedback/put" => ViewerEndpointClass::OwnerOnly,
        "pluginInventory/list" => ViewerEndpointClass::OwnerOnly,
        "mcpManager/probe" => ViewerEndpointClass::OwnerOnly,
        "mcpManager/restart" => ViewerEndpointClass::OwnerOnly,
        "mcpManager/watch" => ViewerEndpointClass::OwnerOnly,
        "permissionPresets/catalog" => ViewerEndpointClass::OwnerOnly,
        "permissionPresets/set" => ViewerEndpointClass::OwnerOnly,
        "llm/discoverModels" => ViewerEndpointClass::OwnerOnly,
        "web/listProviders" => ViewerEndpointClass::OwnerOnly,
        "agentPresets/list" => ViewerEndpointClass::OwnerOnly,
        "agentPresets/read" => ViewerEndpointClass::OwnerOnly,
        "agentPresets/select" => ViewerEndpointClass::OwnerOnly,
        "agentTeams/setEnabled" => ViewerEndpointClass::OwnerOnly,
        "schedule/catalog" => ViewerEndpointClass::OwnerOnly,
        "schedule/create" => ViewerEndpointClass::OwnerOnly,
        "schedule/deliveryLimits" => ViewerEndpointClass::OwnerOnly,
        "schedule/deleteInactive" => ViewerEndpointClass::OwnerOnly,
        "schedule/edit" => ViewerEndpointClass::OwnerOnly,
        "schedule/history" => ViewerEndpointClass::OwnerOnly,
        "schedule/list" => ViewerEndpointClass::OwnerOnly,
        "schedule/run" => ViewerEndpointClass::OwnerOnly,
        "schedule/view" => ViewerEndpointClass::OwnerOnly,
        "subagents/interruptByUser" => ViewerEndpointClass::OwnerOnly,
        "subagents/prompt" => ViewerEndpointClass::OwnerOnly,
        "liveshareShares/audit" => ViewerEndpointClass::OwnerOnly,
        "liveshareShares/capabilities" => ViewerEndpointClass::OwnerOnly,
        "liveshareShares/create" => ViewerEndpointClass::OwnerOnly,
        "liveshareShares/addSessions" => ViewerEndpointClass::OwnerOnly,
        "liveshareShares/identity" => ViewerEndpointClass::OwnerOnly,
        "liveshareShares/list" => ViewerEndpointClass::OwnerOnly,
        "liveshareShares/relay" => ViewerEndpointClass::OwnerOnly,
        "liveshareShares/setCapabilities" => ViewerEndpointClass::OwnerOnly,
        "liveshareShares/setRelay" => ViewerEndpointClass::OwnerOnly,
        "liveshareShares/stop" => ViewerEndpointClass::OwnerOnly,
        "liveshareShares/testPublish" => ViewerEndpointClass::OwnerOnly,
        "liveshareShares/testRelay" => ViewerEndpointClass::OwnerOnly,
        "liveshareShares/updatePermissions" => ViewerEndpointClass::OwnerOnly,
        _ => ViewerEndpointClass::OwnerOnly,
    }
}

/// Session notifications the share policy forwards to a served reader.
pub const VIEWER_FORWARDED_EVENTS: [&str; 5] = [
    "event:api-session/activity",
    "event:api-session/added",
    "event:api-session/error",
    "event:api-session/removed",
    "event:api-session/status",
];

/// Endpoints the share-viewer policy decides, in classification-table order.
pub fn reader_policy_endpoints() -> Vec<&'static str> {
    VIEWER_ENDPOINT_CLASS_TABLE
        .iter()
        .filter_map(|(endpoint, class)| class.is_reader().then_some(*endpoint))
        .collect()
}

/// The endpoint classification table in source order.
pub const VIEWER_ENDPOINT_CLASS_TABLE: &[(&str, ViewerEndpointClass)] = &[
    (
        "llm/listConfigurableProviders",
        ViewerEndpointClass::ReaderGlobalRead,
    ),
    ("llm/listProviders", ViewerEndpointClass::ReaderGlobalRead),
    (
        "session/canOpenWorkspacePath",
        ViewerEndpointClass::ReaderGlobalRead,
    ),
    (
        "session/modelCatalog",
        ViewerEndpointClass::ReaderGlobalRead,
    ),
    ("pluginEvents/follow", ViewerEndpointClass::ReaderGlobalRead),
    (
        "productAnalytics/enabled",
        ViewerEndpointClass::ReaderGlobalRead,
    ),
    (
        "productAnalytics/report",
        ViewerEndpointClass::ReaderGlobalRead,
    ),
    (
        "productAnalytics/watchPolicy",
        ViewerEndpointClass::ReaderGlobalRead,
    ),
    (
        "speech/cancelPreparation",
        ViewerEndpointClass::ReaderGlobalRead,
    ),
    ("speech/catalog", ViewerEndpointClass::ReaderGlobalRead),
    ("speech/follow", ViewerEndpointClass::ReaderGlobalRead),
    ("speech/prepare", ViewerEndpointClass::ReaderGlobalRead),
    ("speech/transcribe", ViewerEndpointClass::ReaderGlobalRead),
    ("commands/list", ViewerEndpointClass::ReaderSessionRead),
    (
        "fileReferences/list",
        ViewerEndpointClass::ReaderSessionRead,
    ),
    ("fileUploads/upload", ViewerEndpointClass::ReaderSessionRead),
    ("session/control", ViewerEndpointClass::ReaderSessionRead),
    ("session/list", ViewerEndpointClass::ReaderSessionRead),
    ("goals/get", ViewerEndpointClass::ReaderSessionRead),
    ("goals/edit", ViewerEndpointClass::ReaderSessionRead),
    ("goals/clear", ViewerEndpointClass::ReaderSessionRead),
    ("goals/complete", ViewerEndpointClass::ReaderSessionRead),
    ("goals/create", ViewerEndpointClass::ReaderSessionRead),
    ("goals/pause", ViewerEndpointClass::ReaderSessionRead),
    ("goals/resume", ViewerEndpointClass::ReaderSessionRead),
    ("job/list", ViewerEndpointClass::ReaderSessionRead),
    ("job/follow", ViewerEndpointClass::ReaderSessionRead),
    (
        "sessionReferenceResolver/candidates",
        ViewerEndpointClass::ReaderSessionRead,
    ),
    (
        "userQuestions/answer",
        ViewerEndpointClass::ReaderSessionRead,
    ),
    (
        "userQuestions/attachWait",
        ViewerEndpointClass::ReaderSessionRead,
    ),
    ("session/attachment", ViewerEndpointClass::ReaderSessionRead),
    ("session/follow", ViewerEndpointClass::ReaderSessionRead),
    ("session/page", ViewerEndpointClass::ReaderSessionRead),
    (
        "session/projections",
        ViewerEndpointClass::ReaderSessionRead,
    ),
    ("skills/list", ViewerEndpointClass::ReaderSessionRead),
    ("session/events", ViewerEndpointClass::ReaderSessionRead),
    (
        "session/observeEvent",
        ViewerEndpointClass::ReaderSessionRead,
    ),
    (
        "session/observeProjections",
        ViewerEndpointClass::ReaderSessionRead,
    ),
    (
        "session/observeState",
        ViewerEndpointClass::ReaderSessionRead,
    ),
    ("session/state", ViewerEndpointClass::ReaderSessionRead),
    ("session/wait", ViewerEndpointClass::ReaderSessionRead),
    ("toolResults/watch", ViewerEndpointClass::ReaderSessionRead),
    ("workspace/follow", ViewerEndpointClass::ReaderWorkspaceRead),
    ("session/prompt", ViewerEndpointClass::ReaderSessionInput),
    ("session/cancel", ViewerEndpointClass::ReaderSessionInput),
    ("session/fork", ViewerEndpointClass::ReaderFork),
    ("session/rename", ViewerEndpointClass::ReaderChildRename),
    ("remoteAccess/follow", ViewerEndpointClass::AlwaysAllowed),
    ("account/cancelSignIn", ViewerEndpointClass::OwnerOnly),
    ("account/getBalance", ViewerEndpointClass::OwnerOnly),
    ("account/getProfile", ViewerEndpointClass::OwnerOnly),
    ("account/getState", ViewerEndpointClass::OwnerOnly),
    (
        "account/getNotificationContent",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("account/getNotifications", ViewerEndpointClass::OwnerOnly),
    (
        "account/reportNotificationEvent",
        ViewerEndpointClass::OwnerOnly,
    ),
    (
        "account/hasRunningAccountTasks",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("account/signOut", ViewerEndpointClass::OwnerOnly),
    ("account/startSignIn", ViewerEndpointClass::OwnerOnly),
    ("account/watch", ViewerEndpointClass::OwnerOnly),
    ("account/watchExpiry", ViewerEndpointClass::OwnerOnly),
    ("commands/execute", ViewerEndpointClass::OwnerOnly),
    ("job/kill", ViewerEndpointClass::OwnerOnly),
    ("session/create", ViewerEndpointClass::OwnerOnly),
    (
        "session/initializeDefaultModel",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("session/openWorkspacePath", ViewerEndpointClass::OwnerOnly),
    ("session/search", ViewerEndpointClass::OwnerOnly),
    ("session/selectModel", ViewerEndpointClass::OwnerOnly),
    ("session/updateQueue", ViewerEndpointClass::OwnerOnly),
    (
        "session/workspacePathApplications",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("sessionStatus/follow", ViewerEndpointClass::OwnerOnly),
    ("sessionStatus/mark", ViewerEndpointClass::OwnerOnly),
    ("credentials/describe", ViewerEndpointClass::OwnerOnly),
    ("credentials/set", ViewerEndpointClass::OwnerOnly),
    ("credentials/unset", ViewerEndpointClass::OwnerOnly),
    ("settings/describe", ViewerEndpointClass::OwnerOnly),
    ("settings/mutate", ViewerEndpointClass::OwnerOnly),
    (
        "settings/openSettingsDocument",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("settings/replace", ViewerEndpointClass::OwnerOnly),
    ("settings/update", ViewerEndpointClass::OwnerOnly),
    ("terminal/attach", ViewerEndpointClass::OwnerOnly),
    ("terminal/close", ViewerEndpointClass::OwnerOnly),
    ("terminal/create", ViewerEndpointClass::OwnerOnly),
    ("terminal/environment", ViewerEndpointClass::OwnerOnly),
    ("terminal/list", ViewerEndpointClass::OwnerOnly),
    ("terminal/rename", ViewerEndpointClass::OwnerOnly),
    ("terminal/retain", ViewerEndpointClass::OwnerOnly),
    ("terminal/shells", ViewerEndpointClass::OwnerOnly),
    ("terminal/watch", ViewerEndpointClass::OwnerOnly),
    (
        "directoryPicker/createDirectory",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("directoryPicker/list", ViewerEndpointClass::OwnerOnly),
    ("directoryPicker/pick", ViewerEndpointClass::OwnerOnly),
    ("workspace/archiveSession", ViewerEndpointClass::OwnerOnly),
    ("workspace/create", ViewerEndpointClass::OwnerOnly),
    ("workspace/delete", ViewerEndpointClass::OwnerOnly),
    (
        "workspace/initializeDefault",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("workspace/insertBefore", ViewerEndpointClass::OwnerOnly),
    (
        "workspace/insertSessionBefore",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("workspace/pinSession", ViewerEndpointClass::OwnerOnly),
    ("workspace/rename", ViewerEndpointClass::OwnerOnly),
    ("workspace/unarchiveSession", ViewerEndpointClass::OwnerOnly),
    ("workspace/unpinSession", ViewerEndpointClass::OwnerOnly),
    ("workspaceFiles/changes", ViewerEndpointClass::OwnerOnly),
    ("workspaceFiles/list", ViewerEndpointClass::OwnerOnly),
    ("workspaceFiles/read", ViewerEndpointClass::OwnerOnly),
    ("workspaceFiles/readBytes", ViewerEndpointClass::OwnerOnly),
    ("workspaceFiles/search", ViewerEndpointClass::OwnerOnly),
    ("workspaceFiles/stat", ViewerEndpointClass::OwnerOnly),
    (
        "pluginManager/cancelInstall",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("pluginManager/inspect", ViewerEndpointClass::OwnerOnly),
    (
        "pluginManager/installBundle",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("pluginManager/listBundles", ViewerEndpointClass::OwnerOnly),
    ("pluginManager/listPlugins", ViewerEndpointClass::OwnerOnly),
    (
        "pluginManager/listVersionExemptions",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("pluginManager/listVersions", ViewerEndpointClass::OwnerOnly),
    (
        "pluginManager/readBundleDetail",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("pluginManager/registries", ViewerEndpointClass::OwnerOnly),
    ("pluginManager/removeBundle", ViewerEndpointClass::OwnerOnly),
    (
        "pluginManager/setBundleEnabled",
        ViewerEndpointClass::OwnerOnly,
    ),
    (
        "pluginManager/setPluginEnabled",
        ViewerEndpointClass::OwnerOnly,
    ),
    (
        "pluginManager/setVersionExemption",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("pluginManager/updateBundle", ViewerEndpointClass::OwnerOnly),
    (
        "pluginManager/waitForInstall",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("pluginMarket/listIndexes", ViewerEndpointClass::OwnerOnly),
    (
        "pluginMarket/readEntryDetail",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("pluginMarket/search", ViewerEndpointClass::OwnerOnly),
    ("pluginMarket/setIndexes", ViewerEndpointClass::OwnerOnly),
    (
        "pluginRegistryProbe/fastest",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("actionCards/act", ViewerEndpointClass::OwnerOnly),
    (
        "pluginRecommendations/describe",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("connectorAccounts/cancel", ViewerEndpointClass::OwnerOnly),
    ("connectorAccounts/start", ViewerEndpointClass::OwnerOnly),
    ("connectorAccounts/watch", ViewerEndpointClass::OwnerOnly),
    ("officeKit/generation", ViewerEndpointClass::OwnerOnly),
    ("officeKit/render", ViewerEndpointClass::OwnerOnly),
    ("speech/configure", ViewerEndpointClass::OwnerOnly),
    ("claudeCodeMods/pressBand", ViewerEndpointClass::OwnerOnly),
    ("claudeCodeMods/watchBand", ViewerEndpointClass::OwnerOnly),
    ("cotTranslation/limits", ViewerEndpointClass::OwnerOnly),
    ("cotTranslation/translate", ViewerEndpointClass::OwnerOnly),
    ("cuaAccess/applicationIcons", ViewerEndpointClass::OwnerOnly),
    ("cuaAccess/applications", ViewerEndpointClass::OwnerOnly),
    (
        "cuaAccess/enablePersistentPtc",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("cuaAccess/openSettings", ViewerEndpointClass::OwnerOnly),
    ("cuaAccess/ptcConfiguration", ViewerEndpointClass::OwnerOnly),
    (
        "cuaAccess/requestPermission",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("cuaAccess/retryApproval", ViewerEndpointClass::OwnerOnly),
    ("cuaAccess/revoke", ViewerEndpointClass::OwnerOnly),
    ("cuaAccess/systemStatus", ViewerEndpointClass::OwnerOnly),
    (
        "dynamicCordisRunner/getClientCode",
        ViewerEndpointClass::OwnerOnly,
    ),
    (
        "dynamicCordisRunner/inventory",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("dynamicCordisRunner/invoke", ViewerEndpointClass::OwnerOnly),
    (
        "dynamicCordisRunner/reportClientGuardFailure",
        ViewerEndpointClass::OwnerOnly,
    ),
    (
        "dynamicCordisRunner/reportRenderFailure",
        ViewerEndpointClass::OwnerOnly,
    ),
    (
        "dynamicCordisRunner/resolveInspectQuery",
        ViewerEndpointClass::OwnerOnly,
    ),
    (
        "dynamicCordisRunner/resolveRequestRun",
        ViewerEndpointClass::OwnerOnly,
    ),
    (
        "dynamicCordisRunner/runHostHalf",
        ViewerEndpointClass::OwnerOnly,
    ),
    (
        "dynamicCordisRunner/settleUserRun",
        ViewerEndpointClass::OwnerOnly,
    ),
    (
        "dynamicCordisRunner/stopFromPanel",
        ViewerEndpointClass::OwnerOnly,
    ),
    (
        "dynamicCordisRunner/syncInspectManifest",
        ViewerEndpointClass::OwnerOnly,
    ),
    (
        "dynamicCordisRunner/undefineFromPanel",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("sessionFeedback/record", ViewerEndpointClass::OwnerOnly),
    ("messageFeedback/delete", ViewerEndpointClass::OwnerOnly),
    ("messageFeedback/list", ViewerEndpointClass::OwnerOnly),
    ("messageFeedback/put", ViewerEndpointClass::OwnerOnly),
    ("pluginInventory/list", ViewerEndpointClass::OwnerOnly),
    ("mcpManager/probe", ViewerEndpointClass::OwnerOnly),
    ("mcpManager/restart", ViewerEndpointClass::OwnerOnly),
    ("mcpManager/watch", ViewerEndpointClass::OwnerOnly),
    ("permissionPresets/catalog", ViewerEndpointClass::OwnerOnly),
    ("permissionPresets/set", ViewerEndpointClass::OwnerOnly),
    ("llm/discoverModels", ViewerEndpointClass::OwnerOnly),
    ("web/listProviders", ViewerEndpointClass::OwnerOnly),
    ("agentPresets/list", ViewerEndpointClass::OwnerOnly),
    ("agentPresets/read", ViewerEndpointClass::OwnerOnly),
    ("agentPresets/select", ViewerEndpointClass::OwnerOnly),
    ("agentTeams/setEnabled", ViewerEndpointClass::OwnerOnly),
    ("schedule/catalog", ViewerEndpointClass::OwnerOnly),
    ("schedule/create", ViewerEndpointClass::OwnerOnly),
    ("schedule/deliveryLimits", ViewerEndpointClass::OwnerOnly),
    ("schedule/deleteInactive", ViewerEndpointClass::OwnerOnly),
    ("schedule/edit", ViewerEndpointClass::OwnerOnly),
    ("schedule/history", ViewerEndpointClass::OwnerOnly),
    ("schedule/list", ViewerEndpointClass::OwnerOnly),
    ("schedule/run", ViewerEndpointClass::OwnerOnly),
    ("schedule/view", ViewerEndpointClass::OwnerOnly),
    ("subagents/interruptByUser", ViewerEndpointClass::OwnerOnly),
    ("subagents/prompt", ViewerEndpointClass::OwnerOnly),
    ("liveshareShares/audit", ViewerEndpointClass::OwnerOnly),
    (
        "liveshareShares/capabilities",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("liveshareShares/create", ViewerEndpointClass::OwnerOnly),
    (
        "liveshareShares/addSessions",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("liveshareShares/identity", ViewerEndpointClass::OwnerOnly),
    ("liveshareShares/list", ViewerEndpointClass::OwnerOnly),
    ("liveshareShares/relay", ViewerEndpointClass::OwnerOnly),
    (
        "liveshareShares/setCapabilities",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("liveshareShares/setRelay", ViewerEndpointClass::OwnerOnly),
    ("liveshareShares/stop", ViewerEndpointClass::OwnerOnly),
    (
        "liveshareShares/testPublish",
        ViewerEndpointClass::OwnerOnly,
    ),
    ("liveshareShares/testRelay", ViewerEndpointClass::OwnerOnly),
    (
        "liveshareShares/updatePermissions",
        ViewerEndpointClass::OwnerOnly,
    ),
];

/// Assert that two action sets are exactly equal, with missing and unexpected keys in the failure.
pub fn assert_same_viewer_actions<I, J>(actual: I, expected: J, label: &str) -> Result<(), String>
where
    I: IntoIterator<Item = String>,
    J: IntoIterator<Item = String>,
{
    let actual: BTreeSet<String> = actual.into_iter().collect();
    let expected: BTreeSet<String> = expected.into_iter().collect();
    let missing: Vec<_> = expected.difference(&actual).cloned().collect();
    let unexpected: Vec<_> = actual.difference(&expected).cloned().collect();
    if missing.is_empty() && unexpected.is_empty() {
        return Ok(());
    }
    Err(format!(
        "liveshare: {label} must name exactly the same actions; missing {missing:?}; unexpected {unexpected:?}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_preserves_complete_source_order_and_classes() {
        assert_eq!(VIEWER_ENDPOINT_CLASS_TABLE.len(), 200);
        assert_eq!(
            viewer_endpoint_class("session/prompt"),
            ViewerEndpointClass::ReaderSessionInput
        );
        assert_eq!(
            viewer_endpoint_class("session/fork"),
            ViewerEndpointClass::ReaderFork
        );
        assert_eq!(
            viewer_endpoint_class("remoteAccess/follow"),
            ViewerEndpointClass::AlwaysAllowed
        );
        assert_eq!(
            viewer_endpoint_class("terminal/list"),
            ViewerEndpointClass::OwnerOnly
        );
        assert!(reader_policy_endpoints().contains(&"session/prompt"));
        assert!(!reader_policy_endpoints().contains(&"remoteAccess/follow"));
    }
}
