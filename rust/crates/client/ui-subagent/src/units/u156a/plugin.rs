//! Composition metadata and narrow facades for the client slot/plugin lanes.
//!
//! The GPUI slot registry and workspace/sidebar services are owned by other
//! migration lanes. These values preserve the externally visible registration
//! names, ids, ordering, priority, locale namespace, and read-only selector so
//! integration can bind the native views without re-deriving oracle constants.

use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use super::copy::NS;
use super::model::{
    FormatStatus, ProjectionSnapshot, ProjectionState, ReadOnlyReason, SessionId, SessionSummary,
    SubagentMode, select_read_only_subagent,
};
use super::tree::SessionAction;

/// Narrow backend facade for the sessions object layer, which is owned by a
/// separate migration lane. Implementations use interior mutability/shared
/// object handles: after a refresh future resolves, the synchronous snapshot
/// methods must expose the newly published state.
pub trait CatalogProjectionBackend {
    fn refresh_projections(
        &self,
        session_id: SessionId,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>>>>;
    fn projection(&self, session_id: &str) -> Option<ProjectionSnapshot>;
    fn summary(&self, session_id: &str) -> Option<SessionSummary>;
}

/// Exact `prepareCatalog` orchestration from the oracle plugin body: refresh
/// the parent level, then refresh each non-external direct child unless its
/// format/projection requires migration or its projection is already in error.
pub async fn prepare_catalog_level(
    backend: Rc<dyn CatalogProjectionBackend>,
    parent_session_id: SessionId,
) -> Result<(), String> {
    backend
        .refresh_projections(parent_session_id.clone())
        .await?;
    let Some(parent) = backend.projection(&parent_session_id) else {
        return Ok(());
    };
    if parent.state != ProjectionState::Ready {
        return Ok(());
    }
    for entry in parent.values.subagent_catalog.unwrap_or_default() {
        if entry.mode.is_external() {
            continue;
        }
        let migration = backend
            .summary(&entry.id)
            .and_then(|summary| summary.format_status)
            == Some(FormatStatus::MigrationRequired)
            || backend.projection(&entry.id).is_some_and(|projection| {
                matches!(
                    projection.state,
                    ProjectionState::MigrationRequired | ProjectionState::Error
                )
            });
        if migration {
            continue;
        }
        backend.refresh_projections(entry.id).await?;
    }
    Ok(())
}

/// Bind preparation as a fire-and-forget level read. A rejection is logged and
/// the next expansion or retry prepares the level again.
pub fn level_preparer(backend: Rc<dyn CatalogProjectionBackend>) -> SessionAction {
    Rc::new(move |session_id, _, cx| {
        let backend = backend.clone();
        cx.spawn(async move |_| {
            if let Err(error) = prepare_catalog_level(backend, session_id).await {
                eprintln!("[ui-subagent] catalog discovery failed: {error}");
            }
        })
        .detach();
    })
}

/// Static facts of one slot registration in `client/index.ts`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotRegistrationPlan {
    pub slot: &'static str,
    pub id: Option<&'static str>,
    pub key: Option<&'static str>,
    pub order: Option<i32>,
    pub priority: Option<i32>,
    pub locale: &'static str,
}

/// Header lineage registration.
pub const HEADER_LINEAGE_REGISTRATION: SlotRegistrationPlan = SlotRegistrationPlan {
    slot: "conversation.session.header.lineage",
    id: None,
    key: None,
    order: None,
    priority: None,
    locale: NS,
};

/// Panel section registration. It is after change requests (100) and before
/// shared tasks (250).
pub const SECTION_REGISTRATION: SlotRegistrationPlan = SlotRegistrationPlan {
    slot: "conversation.session.panel.section",
    id: Some("subagents"),
    key: None,
    order: Some(200),
    priority: None,
    locale: NS,
};

/// Progress registration rendered beside the section title.
pub const PROGRESS_REGISTRATION: SlotRegistrationPlan = SlotRegistrationPlan {
    slot: "conversation.session.panel.section.actions",
    id: None,
    key: Some("subagents"),
    order: None,
    priority: None,
    locale: NS,
};

/// Running-dot registration. It stays below an attention mark, which paints
/// above running dots.
pub const RUNNING_INDICATOR_REGISTRATION: SlotRegistrationPlan = SlotRegistrationPlan {
    slot: "conversation.session.panel.indicator",
    id: Some("subagents.running"),
    key: None,
    order: Some(10),
    priority: None,
    locale: NS,
};

/// Composer registration. Negative priority lets this owner claim read-only
/// catalog-addressed conversations before the normal composer.
pub const READ_ONLY_COMPOSER_REGISTRATION: SlotRegistrationPlan = SlotRegistrationPlan {
    slot: "conversation.composer",
    id: None,
    key: None,
    order: None,
    priority: Some(-10),
    locale: NS,
};

/// All registrations owned by this migration unit, in oracle registration
/// order. The sidebar-chat registrations intentionally are absent: that
/// surface is owned by migration unit `u156b`.
pub const REGISTRATIONS: [SlotRegistrationPlan; 5] = [
    HEADER_LINEAGE_REGISTRATION,
    SECTION_REGISTRATION,
    PROGRESS_REGISTRATION,
    RUNNING_INDICATOR_REGISTRATION,
    READ_ONLY_COMPOSER_REGISTRATION,
];

/// Narrow owner currency for the composer chain: only the catalog mode is
/// needed by the selector. Integration maps the conversation owner's subagent
/// address to this value.
pub fn select_read_only_for_mode(mode: Option<SubagentMode>) -> Option<ReadOnlyReason> {
    select_read_only_subagent(mode)
}
