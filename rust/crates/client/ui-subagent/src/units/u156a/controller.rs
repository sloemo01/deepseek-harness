//! Adapter from the client Session Controller catalog to the subagent catalog
//! projection backend port.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use dsh_api_session_controller::units::u003::{
    ClientSessions, ProjectionLoadState, SessionFormatStatus as ControllerFormatStatus,
    SessionOrigin as ControllerSessionOrigin,
};
use dsh_prelude::serde_json::Value;

use super::model::{
    ActiveTurnTiming, CatalogEntry, FormatStatus, ProjectionSnapshot, ProjectionState,
    ProjectionValues, SessionOrigin, SessionSummary, SubagentMode, SubagentTiming,
    SummaryProjections, TokenUsage,
};
use super::plugin::CatalogProjectionBackend;

/// Catalog projection backend backed by the real `ClientSessions` catalog and
/// its projection stores. Refresh observes the Controller's state publication
/// model: transport failures are represented in the projection snapshot rather
/// than being replaced by a second local error channel.
#[derive(Clone)]
pub struct ControllerCatalogProjectionBackend {
    sessions: Arc<ClientSessions>,
}

impl ControllerCatalogProjectionBackend {
    pub fn new(sessions: Arc<ClientSessions>) -> Self {
        Self { sessions }
    }

    pub fn sessions(&self) -> &Arc<ClientSessions> {
        &self.sessions
    }
}

impl CatalogProjectionBackend for ControllerCatalogProjectionBackend {
    fn refresh_projections(
        &self,
        session_id: String,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>>>> {
        let sessions = Arc::clone(&self.sessions);
        Box::pin(async move {
            sessions.refresh_projections(session_id.into()).await;
            Ok(())
        })
    }

    fn projection(&self, session_id: &str) -> Option<ProjectionSnapshot> {
        let id = dsh_api_session_controller::units::u003::SessionId::new(session_id);
        self.sessions
            .list_snapshot()
            .projections_by_session
            .get(&id)
            .map(projection_snapshot)
    }

    fn summary(&self, session_id: &str) -> Option<SessionSummary> {
        let id = dsh_api_session_controller::units::u003::SessionId::new(session_id);
        self.sessions
            .list_snapshot()
            .by_id
            .get(&id)
            .map(session_summary)
    }
}

fn integer(value: Option<&Value>) -> Option<i64> {
    value.and_then(Value::as_i64).or_else(|| {
        value
            .and_then(Value::as_u64)
            .and_then(|value| i64::try_from(value).ok())
    })
}

fn unsigned(value: Option<&Value>) -> Option<u64> {
    value.and_then(Value::as_u64).or_else(|| {
        value
            .and_then(Value::as_i64)
            .and_then(|value| u64::try_from(value).ok())
    })
}

fn string(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(str::to_owned)
}

fn subagent_mode(value: Option<&Value>) -> SubagentMode {
    match value.and_then(Value::as_str) {
        Some("one-shot") => SubagentMode::OneShot,
        Some("external") => SubagentMode::External,
        Some("continuable") => SubagentMode::Continuable,
        _ => SubagentMode::Unknown,
    }
}

fn catalog_entry(value: &Value) -> Option<CatalogEntry> {
    let object = value.as_object()?;
    Some(CatalogEntry {
        id: string(object.get("id"))?,
        created_at: integer(object.get("createdAt")).unwrap_or(0),
        mode: subagent_mode(object.get("mode")),
        label: string(object.get("label")),
        name: string(object.get("name")),
    })
}

fn token_usage(value: Option<&Value>) -> Option<TokenUsage> {
    let object = value?.as_object()?;
    Some(TokenUsage {
        uncached_input_tokens: unsigned(object.get("uncachedInputTokens")).unwrap_or(0),
        output_tokens: unsigned(object.get("outputTokens")).unwrap_or(0),
        cache_read_tokens: unsigned(object.get("cacheReadTokens")).unwrap_or(0),
        cache_write_tokens: unsigned(object.get("cacheWriteTokens")).unwrap_or(0),
    })
}

fn subagent_timing(value: Option<&Value>) -> Option<SubagentTiming> {
    let object = value?.as_object()?;
    let active = object
        .get("active")
        .and_then(Value::as_object)
        .and_then(|active| {
            Some(ActiveTurnTiming {
                since: integer(active.get("since"))?,
                through: integer(active.get("through"))?,
            })
        });
    Some(SubagentTiming {
        settled_ms: integer(object.get("settledMs")).unwrap_or(0),
        active,
        last_turn_completed: object.get("lastTurnCompleted").and_then(Value::as_bool),
    })
}

fn projection_values(
    values: &dsh_api_session_controller::units::u003::SessionProjectionValues,
) -> ProjectionValues {
    ProjectionValues {
        subagent_catalog: values
            .get("subagentCatalog")
            .and_then(Value::as_array)
            .map(|entries| entries.iter().filter_map(catalog_entry).collect()),
    }
}

fn projection_state(state: ProjectionLoadState) -> ProjectionState {
    match state {
        ProjectionLoadState::Idle => ProjectionState::Idle,
        ProjectionLoadState::Loading => ProjectionState::Loading,
        ProjectionLoadState::Ready => ProjectionState::Ready,
        ProjectionLoadState::MigrationRequired => ProjectionState::MigrationRequired,
        ProjectionLoadState::Error => ProjectionState::Error,
    }
}

/// Project the Controller's explicit projection snapshot without changing its
/// lifecycle or dropping malformed members silently at the aggregate level:
/// only rows carrying the contract-required string `id` materialize as catalog
/// entries, matching the model's inability to address an id-less child.
pub fn projection_snapshot(
    snapshot: &dsh_api_session_controller::units::u003::SessionProjectionSnapshot,
) -> ProjectionSnapshot {
    ProjectionSnapshot {
        state: projection_state(snapshot.state),
        error: snapshot.error.as_ref().map(|error| error.message.clone()),
        values: projection_values(&snapshot.values),
    }
}

fn format_status(status: ControllerFormatStatus) -> FormatStatus {
    match status {
        ControllerFormatStatus::Current => FormatStatus::Current,
        ControllerFormatStatus::MigrationRequired => FormatStatus::MigrationRequired,
    }
}

/// Project one Controller catalog row, including the exact projection facts
/// the subagent UI reads.
pub fn session_summary(
    row: &dsh_api_session_controller::units::u003::ClientSessionSummary,
) -> SessionSummary {
    let projections = row.projection_values.as_ref();
    SessionSummary {
        id: row.id.to_string(),
        title: row.title.clone(),
        updated_at: row.updated_at,
        running: row.running,
        format_status: row.format_status.map(format_status),
        parent_id: row.parent_id.as_ref().map(ToString::to_string),
        origin: row.origin.map(|origin| match origin {
            ControllerSessionOrigin::Subagent => SessionOrigin::Subagent,
        }),
        projection_values: SummaryProjections {
            token_usage: token_usage(projections.and_then(|values| values.get("tokenUsage"))),
            subagent_timing: subagent_timing(
                projections.and_then(|values| values.get("subagentTiming")),
            ),
        },
    }
}
