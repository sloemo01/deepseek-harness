// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code)]


// source: packages/api/workspace-controller/src/client/index.ts
pub type WorkspaceBaselineFrame = Extract<WorkspaceFollowFrame, serde_json::Value>;


// source: packages/api/workspace-controller/src/client/index.ts
pub type WorkspaceStateStream = RemoteSnapshotStream<WorkspaceBaselineFrame, WorkspaceFollowIncrement>;


// source: packages/api/workspace-controller/src/client/index.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct WorkspaceStateStreamOptions {
    pub accept: WorkspaceFollowSink,
    #[serde(rename = "carrierFailed")]
    pub carrier_failed: Option<serde_json::Value>,
    pub failed: serde_json::Value,
}


// source: packages/client/ui-workspace/src/client/index.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ArchiveNotice {
    pub text: String,
    pub tone: String,
}


// source: packages/client/ui-workspace/src/client/session-actions/context-menus.tsx
pub type Actions = serde_json::Value;

