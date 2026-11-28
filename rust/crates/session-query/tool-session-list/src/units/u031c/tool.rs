//! Tool registration surface for `list_workspace` and `list_session`.
//!
//! Rust migration of `packages/session-query/tool-session-list/src/index.ts`.
//! A full Cordis plugin runtime is owned by another migration lane, so this
//! module exposes registry-ready local tool objects. Their public methods map
//! one-to-one to the TypeScript `ToolDefinition` callbacks and can be adapted
//! into the canonical `dsh-core-tools` registry without changing behavior.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value, json};
use tokio_util::sync::CancellationToken;

use super::error::{SessionListError, ToolArgsError};
use super::facades::SessionListServices;
use super::list::{list_sessions, list_workspaces};
use super::pagination::{PageInput, SessionListInput};
use super::schema::{
    LIST_SESSION_DESCRIPTION, LIST_WORKSPACE_DESCRIPTION, session_output_schema,
    session_parameters_schema, validate_session_arguments, validate_workspace_arguments,
    workspace_output_schema, workspace_parameters_schema,
};

/// A text content block in the harness's Native/model content representation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ContentBlock {
    /// Plain model-visible text.
    Text { text: String },
}

/// Which of the two plugin tools one object dispatches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionListToolKind {
    /// `list_workspace`
    Workspace,
    /// `list_session`
    Session,
}

impl SessionListToolKind {
    /// Stable model-facing tool name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Workspace => "list_workspace",
            Self::Session => "list_session",
        }
    }

    /// Pure pending-card title.
    pub fn presentation_title(self) -> &'static str {
        match self {
            Self::Workspace => "List workspaces",
            Self::Session => "List sessions",
        }
    }
}

/// Immutable runtime facade behind the two registered tools.
#[derive(Clone)]
pub struct SessionListRuntime {
    services: SessionListServices,
}

impl SessionListRuntime {
    /// Bind the pure implementation to service facades.
    pub fn new(services: SessionListServices) -> Self {
        Self { services }
    }

    /// Access the service bundle for integration adapters.
    pub fn services(&self) -> &SessionListServices {
        &self.services
    }

    /// Read one Workspace metadata page.
    pub fn list_workspaces(
        &self,
        input: &PageInput,
        signal: &CancellationToken,
    ) -> Result<Vec<super::list::WorkspaceListItem>, SessionListError> {
        list_workspaces(&self.services, input, signal)
    }

    /// Read one Session metadata page.
    pub async fn list_sessions(
        &self,
        input: &SessionListInput,
        signal: &CancellationToken,
    ) -> Result<Vec<super::list::SessionListItem>, SessionListError> {
        list_sessions(&self.services, input, signal).await
    }

    /// Construct both registry-ready tool definitions in the oracle's
    /// registration order: `list_workspace`, then `list_session`.
    pub fn tools(&self) -> [SessionListTool; 2] {
        [
            SessionListTool {
                kind: SessionListToolKind::Workspace,
                runtime: self.clone(),
            },
            SessionListTool {
                kind: SessionListToolKind::Session,
                runtime: self.clone(),
            },
        ]
    }
}

/// Registry-ready behavior of one Session-listing tool.
///
/// This is a narrow local facade for the `ToolDefinition` contract owned by
/// `dsh-core-tools`: schema fields, execution, output rendering, concurrency
/// classification, and pending-call presentation are all present. Tool
/// registration/disposal effects belong to the Cordis integration lane.
#[derive(Clone)]
pub struct SessionListTool {
    kind: SessionListToolKind,
    runtime: SessionListRuntime,
}

impl SessionListTool {
    /// Which plugin tool this is.
    pub fn kind(&self) -> SessionListToolKind {
        self.kind
    }

    /// Stable model-facing name.
    pub fn name(&self) -> &'static str {
        self.kind.name()
    }

    /// Stable model-facing description.
    pub fn description(&self) -> &'static str {
        match self.kind {
            SessionListToolKind::Workspace => LIST_WORKSPACE_DESCRIPTION,
            SessionListToolKind::Session => LIST_SESSION_DESCRIPTION,
        }
    }

    /// Raw JSON Schema projected into provider tool schemas.
    pub fn parameters(&self) -> Value {
        match self.kind {
            SessionListToolKind::Workspace => workspace_parameters_schema(),
            SessionListToolKind::Session => session_parameters_schema(),
        }
    }

    /// Raw canonical-output JSON Schema enforced by the tool executor.
    pub fn output_schema(&self) -> Value {
        match self.kind {
            SessionListToolKind::Workspace => workspace_output_schema(),
            SessionListToolKind::Session => session_output_schema(),
        }
    }

    /// Validate raw call arguments against this tool's parameter schema.
    pub fn validate_arguments(&self, args: &Value) -> Vec<String> {
        match self.kind {
            SessionListToolKind::Workspace => validate_workspace_arguments(args),
            SessionListToolKind::Session => validate_session_arguments(args),
        }
    }

    /// Whether the call may join a parallel group.
    ///
    /// Both oracle implementations declare unconditional concurrency safety,
    /// but `defineTool` first validates replayed/runtime arguments and returns
    /// `false` for invalid input. This method preserves that wrapper behavior.
    pub fn is_concurrency_safe(&self, args: &Value) -> bool {
        self.validate_arguments(args).is_empty()
    }

    /// Pure pending-state presenter.
    ///
    /// Invalid replayed arguments return `None` (generic presentation) rather
    /// than throwing, exactly like the `defineTool` wrapper in TypeScript.
    pub fn present_call(&self, args: &Value) -> Option<Value> {
        if !self.validate_arguments(args).is_empty() {
            return None;
        }
        Some(json!({
            "card": "generic",
            "title": self.kind.presentation_title(),
            "kind": "read",
            "rawInput": args.clone(),
        }))
    }

    /// Execute one schema-validated call and return its canonical JSON value.
    ///
    /// Schema violations are raised before any registry, cache, query, or
    /// persistence read. Unknown root properties are accepted because the
    /// oracle's implicit parameter object is open.
    pub async fn execute(
        &self,
        args: &Value,
        signal: &CancellationToken,
    ) -> Result<Value, SessionListError> {
        let violations = self.validate_arguments(args);
        if !violations.is_empty() {
            return Err(ToolArgsError::new(violations).into());
        }

        match self.kind {
            SessionListToolKind::Workspace => {
                let input = page_input_from_value(args);
                let value = self.runtime.list_workspaces(&input, signal)?;
                Ok(serde_json::to_value(value).expect("workspace rows are lossless JSON"))
            }
            SessionListToolKind::Session => {
                let input = session_input_from_value(args);
                let value = self.runtime.list_sessions(&input, signal).await?;
                Ok(serde_json::to_value(value).expect("session rows are lossless JSON"))
            }
        }
    }

    /// Render the canonical output as Native/model content.
    ///
    /// The oracle renderer is `[{ type: 'text', text: JSON.stringify(value) }]`
    /// with no whitespace-added serialization.
    pub fn render_output(&self, value: &Value) -> Vec<ContentBlock> {
        vec![ContentBlock::Text {
            text: serde_json::to_string(value).expect("serde_json::Value is serializable"),
        }]
    }
}

fn number_argument(args: &Value, name: &str) -> Option<f64> {
    args.get(name).and_then(Value::as_f64)
}

fn page_input_from_value(args: &Value) -> PageInput {
    PageInput {
        limit: number_argument(args, "limit"),
        offset: number_argument(args, "offset"),
    }
}

fn session_input_from_value(args: &Value) -> SessionListInput {
    SessionListInput {
        workspace_id: args
            .get("workspace_id")
            .and_then(Value::as_str)
            .map(str::to_owned),
        archived: args.get("archived").and_then(Value::as_bool),
        page: page_input_from_value(args),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::Arc;

    use dsh_core::ids::{SessionId, WorkspaceId};
    use dsh_core::session_header::SessionHeader;
    use dsh_prelude::serde_json::json;
    use dsh_prelude::{anyhow, async_trait};
    use tokio_util::sync::CancellationToken;

    use super::{ContentBlock, SessionListRuntime};
    use crate::units::u031c::facades::{
        CachedListSnapshot, LiveListMetadata, LiveSessionMetadataFacade, SessionListServices,
        SessionProjectionCacheFacade, SessionQueryFacade, WorkspaceListRecord,
        WorkspaceRegistryFacade,
    };

    struct EmptyRegistry;

    impl WorkspaceRegistryFacade for EmptyRegistry {
        fn list_workspaces(&self) -> anyhow::Result<Vec<WorkspaceListRecord>> {
            Ok(vec![WorkspaceListRecord {
                id: WorkspaceId::from("w"),
                title: "Workspace".to_owned(),
                path: "/tmp/w".to_owned(),
                created_at: "2026-01-01T00:00:00.000Z".to_owned(),
                updated_at: "2026-01-02T00:00:00.000Z".to_owned(),
            }])
        }

        fn workspace_session_headers(
            &self,
            _id: &WorkspaceId,
        ) -> anyhow::Result<Option<Vec<SessionHeader>>> {
            Ok(None)
        }

        fn archived_session_ids(&self) -> anyhow::Result<HashSet<SessionId>> {
            Ok(HashSet::new())
        }
    }

    struct EmptyQuery;

    #[async_trait]
    impl SessionQueryFacade for EmptyQuery {
        async fn list_sessions(
            &self,
            _signal: CancellationToken,
        ) -> anyhow::Result<Vec<SessionHeader>> {
            Ok(Vec::new())
        }
    }

    struct NoLive;

    impl LiveSessionMetadataFacade for NoLive {
        fn live_list_metadata(&self, _id: &SessionId) -> anyhow::Result<Option<LiveListMetadata>> {
            Ok(None)
        }
    }

    struct NoCache;

    impl SessionProjectionCacheFacade for NoCache {
        fn cached_snapshot(
            &self,
            _header: &SessionHeader,
        ) -> anyhow::Result<Option<CachedListSnapshot>> {
            Ok(None)
        }

        fn cached_predecessor_title(
            &self,
            _header: &SessionHeader,
        ) -> anyhow::Result<Option<CachedListSnapshot>> {
            Ok(None)
        }
    }

    fn runtime() -> SessionListRuntime {
        SessionListRuntime::new(SessionListServices {
            workspace_registry: Arc::new(EmptyRegistry),
            session_query: Arc::new(EmptyQuery),
            live_sessions: Arc::new(NoLive),
            projection_cache: Some(Arc::new(NoCache)),
        })
    }

    #[tokio::test]
    async fn executes_workspace_tool_and_renders_minified_json() {
        let tool = runtime().tools()[0].clone();
        let value = tool
            .execute(&json!({}), &CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(value[0]["workspace_id"], "w");
        let content = tool.render_output(&value);
        let ContentBlock::Text { text } = &content[0];
        assert!(text.starts_with("[{\"workspace_id\":\"w\""));
        assert!(!text.contains(": "));
    }

    #[tokio::test]
    async fn presentation_is_generic_read_and_softly_validated() {
        let tool = runtime().tools()[1].clone();
        let args = json!({"workspace_id":"w1","archived":true,"limit":5,"offset":10});
        assert_eq!(
            tool.present_call(&args).unwrap(),
            json!({
                "card": "generic",
                "title": "List sessions",
                "kind": "read",
                "rawInput": args,
            })
        );
        assert!(tool.is_concurrency_safe(&args));
        assert!(tool.present_call(&json!({"limit": 1.5})).is_none());
        assert!(!tool.is_concurrency_safe(&json!({"limit": 1.5})));
    }

    #[tokio::test]
    async fn schema_validation_happens_before_service_reads() {
        let tool = runtime().tools()[0].clone();
        let error = tool
            .execute(&json!({"limit": 1.5}), &CancellationToken::new())
            .await
            .unwrap_err();
        assert_eq!(error.error_name(), Some("ToolArgsError"));
        assert_eq!(error.code(), Some("INVALID_ARGS"));
    }
}
