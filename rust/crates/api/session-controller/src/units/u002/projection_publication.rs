//! Session-projection publication into the shipped Remote data plane.
//!
//! This adapter is deliberately narrow: projection owner crates remain the
//! only fold authorities, while this file converts registry snapshots and
//! change notifications into the exact `sessionController` wire vocabulary.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Weak};

use dsh_llm_token_meter::usage_projection::token_usage_projection_definition;
use dsh_prelude::async_trait;
use dsh_prelude::serde_json::Value;
use dsh_session_query_session_query::list_metadata_projection::session_list_metadata_projection_definition;
use dsh_session_session_persistence::SessionPersistenceRuntime;
use dsh_session_session_projection::integration::SessionProjectionRuntime;
use dsh_session_session_projection::units::u038a::ProjectionSession;

use crate::units::u002::agent::{ObserveFailure, SessionObservation};
use crate::units::u002::control::{
    ControlProjectionSource, SessionControlController, SessionProjectionSnapshot,
};
use crate::units::u002::history_controller::{HistoryPersistenceStat, HistoryRuntimeFacade};
use crate::units::u002::lifecycle::CancellationToken;
use crate::units::u002::list::{LiveSessionListFacts, SessionListRuntimeFacade};
use crate::units::u002::listeners::ListenerBuffer;
use crate::units::u002::wire::{
    JsonMap, ProjectionChange, ProjectionHintKind, SessionProjectionBaseline,
    SessionProjectionFrame, SessionProjectionHints, SessionWireHeader,
};
use crate::units::u003::remote::CancelToken;
use crate::units::u010b::assistant_streams::SessionAssistantStreamsListener;
use crate::units::u010b::web_controller::{
    WebEventReceiver, WebHistoryController, WebSessionObservation,
};

/// Register the projection folds whose owner implementations are complete in
/// the shipped Rust data plane. This is the Host composition point required by
/// the oracle: four lane folds are registered by the integration runtime and
/// the two owner crates are registered as canonical trait units so their strict
/// state/view validation reaches checkpoints and wire reads unchanged.
pub fn register_shipped_projection_units(
    runtime: &SessionProjectionRuntime,
) -> Result<Vec<String>, String> {
    let mut keys = runtime.register_ready_units()?;
    keys.push(
        runtime
            .register_projection(token_usage_projection_definition())?
            .key,
    );
    keys.push(
        runtime
            .register_projection(session_list_metadata_projection_definition())?
            .key,
    );
    Ok(keys)
}

/// The installed projection plane: one registry/runtime owner plus its Remote
/// publication adapter. Keeping both under one value prevents the publication
/// subscription from outliving the composition that created it.
pub struct ShippedProjectionPlane {
    runtime: Arc<SessionProjectionRuntime>,
    publication: Arc<SessionProjectionPublication>,
    keys: Vec<String>,
}

impl ShippedProjectionPlane {
    pub fn runtime(&self) -> Arc<SessionProjectionRuntime> {
        self.runtime.clone()
    }

    pub fn publication(&self) -> Arc<SessionProjectionPublication> {
        self.publication.clone()
    }

    pub fn keys(&self) -> &[String] {
        &self.keys
    }

    /// Decorate the passive history facade supplied by Session-query and
    /// persistence composition. Exact live reads and opening snapshots then
    /// carry the projection baseline without making this plane own cold reads.
    pub fn history_facade(
        &self,
        inner: Arc<dyn HistoryRuntimeFacade>,
    ) -> ProjectedHistoryRuntimeFacade {
        ProjectedHistoryRuntimeFacade::new(inner, self.publication.clone())
    }

    /// Decorate the runtime list adapter with live sequenced projection hints.
    pub fn list_facade(
        &self,
        inner: Arc<dyn SessionListRuntimeFacade>,
    ) -> ProjectedSessionListRuntimeFacade {
        ProjectedSessionListRuntimeFacade::new(inner, self.publication.clone())
    }

    /// Decorate the web history controller so opening follow snapshots expose
    /// the exact live projection baseline.
    pub fn web_history_controller(
        &self,
        inner: Arc<dyn WebHistoryController>,
    ) -> ProjectedWebHistoryController {
        ProjectedWebHistoryController::new(inner, self.publication.clone())
    }
}

/// Install the complete shipped projection publication path over the Session
/// persistence owner. Every session materialized after installation is
/// attached before consumers can observe it through the store; already
/// materialized sessions are backfilled by `install_projection_runtime`.
pub fn install_shipped_projection_plane(
    persistence: &SessionPersistenceRuntime,
) -> Result<ShippedProjectionPlane, String> {
    let runtime = SessionProjectionRuntime::new();
    let keys = register_shipped_projection_units(runtime.as_ref())?;
    persistence.install_projection_runtime(runtime.clone());
    let publication = SessionProjectionPublication::new(runtime.clone());
    Ok(ShippedProjectionPlane {
        runtime,
        publication,
        keys,
    })
}

/// Control-plane snapshot source backed by the canonical projection runtime.
pub struct RuntimeControlProjectionSource {
    runtime: Arc<SessionProjectionRuntime>,
}

impl RuntimeControlProjectionSource {
    pub fn new(runtime: Arc<SessionProjectionRuntime>) -> Self {
        Self { runtime }
    }
}

impl ControlProjectionSource for RuntimeControlProjectionSource {
    fn projection_snapshots(&self) -> Vec<SessionProjectionSnapshot> {
        self.runtime
            .attached_facades()
            .into_iter()
            .map(|facade| {
                let snapshot = self.runtime.registry().snapshot(facade.as_ref(), None);
                SessionProjectionSnapshot {
                    session_id: facade.session().id().as_str().to_owned(),
                    as_of_seq: snapshot.as_of_seq,
                    values: snapshot.values.into_iter().collect::<BTreeMap<_, _>>(),
                }
            })
            .collect()
    }
}

fn projection_changes(changes: &[(String, Value)]) -> Vec<ProjectionChange> {
    changes
        .iter()
        .map(|(key, val)| ProjectionChange {
            key: key.clone(),
            val: val.clone(),
        })
        .collect()
}

fn facade_for_token(
    runtime: &SessionProjectionRuntime,
    token: u64,
) -> Option<Arc<dsh_session_session_projection::integration::LiveProjectionSession>> {
    runtime
        .attached_facades()
        .into_iter()
        .find(|facade| facade.token() == token)
}

/// History facade decorator that injects exact live projection baselines into
/// passive observation snapshots and answers the controller's live fast path.
/// Cold reads, persistence stats, cancellation, and migration-cache hints stay
/// owned by the wrapped Session-query/persistence adapter.
pub struct ProjectedHistoryRuntimeFacade {
    inner: Arc<dyn HistoryRuntimeFacade>,
    publication: Arc<SessionProjectionPublication>,
}

impl ProjectedHistoryRuntimeFacade {
    pub fn new(
        inner: Arc<dyn HistoryRuntimeFacade>,
        publication: Arc<SessionProjectionPublication>,
    ) -> Self {
        Self { inner, publication }
    }
}

#[async_trait]
impl HistoryRuntimeFacade for ProjectedHistoryRuntimeFacade {
    async fn observe_session(
        &self,
        session_id: &str,
        projection: bool,
        cancel: CancellationToken,
    ) -> Result<SessionObservation, ObserveFailure> {
        let mut observation = self
            .inner
            .observe_session(session_id, projection, cancel)
            .await?;
        if projection && let Some(baseline) = self.publication.live_projection_baseline(session_id)
        {
            observation.projections = Some(baseline);
        }
        Ok(observation)
    }

    fn live_projection_baseline(&self, session_id: &str) -> Option<SessionProjectionBaseline> {
        self.publication.live_projection_baseline(session_id)
    }

    async fn persistence_stat(
        &self,
        session_id: &str,
        cancel: CancellationToken,
    ) -> Result<Option<HistoryPersistenceStat>, String> {
        self.inner.persistence_stat(session_id, cancel).await
    }

    fn cached_projection_values(&self, header: &SessionWireHeader) -> JsonMap {
        self.inner.cached_projection_values(header)
    }
}

/// List-runtime decorator that fills live sequenced projection hints from the
/// canonical registry. Ownership of agent/running facts and cold cache reads
/// remains in the wrapped runtime adapter.
pub struct ProjectedSessionListRuntimeFacade {
    inner: Arc<dyn SessionListRuntimeFacade>,
    publication: Arc<SessionProjectionPublication>,
}

impl ProjectedSessionListRuntimeFacade {
    pub fn new(
        inner: Arc<dyn SessionListRuntimeFacade>,
        publication: Arc<SessionProjectionPublication>,
    ) -> Self {
        Self { inner, publication }
    }
}

impl SessionListRuntimeFacade for ProjectedSessionListRuntimeFacade {
    fn live_facts(&self, session_id: &str) -> Option<LiveSessionListFacts> {
        let mut facts = self.inner.live_facts(session_id)?;
        if let Some(hints) = self.publication.summary_hints(session_id) {
            if let Some(metadata) = hints.values.get("sessionListMetadata") {
                if let Some(blank) = metadata.get("blank").and_then(Value::as_bool) {
                    facts.blank = blank;
                }
                if let Some(last_prompt_at) = metadata.get("lastPromptAt").and_then(Value::as_i64) {
                    facts.last_prompt_at = Some(last_prompt_at);
                }
            }
            facts.projections = Some(hints);
        }
        Some(facts)
    }

    fn cold_projection_hints(&self, header: &SessionWireHeader) -> Option<SessionProjectionHints> {
        self.inner.cold_projection_hints(header)
    }
}

/// Web history decorator whose exact live observation carries the projection
/// baseline used by opening follow snapshots. Passive event and assistant
/// stream construction remain owned by the wrapped controller.
pub struct ProjectedWebHistoryController {
    inner: Arc<dyn WebHistoryController>,
    publication: Arc<SessionProjectionPublication>,
}

impl ProjectedWebHistoryController {
    pub fn new(
        inner: Arc<dyn WebHistoryController>,
        publication: Arc<SessionProjectionPublication>,
    ) -> Self {
        Self { inner, publication }
    }
}

#[async_trait]
impl WebHistoryController for ProjectedWebHistoryController {
    async fn using_observation(
        &self,
        session_id: &crate::units::u003::wire::SessionId,
        projection: bool,
        signal: &CancelToken,
    ) -> Result<WebSessionObservation, crate::units::u003::wire::RemoteFailure> {
        let mut observation = self
            .inner
            .using_observation(session_id, projection, signal)
            .await?;
        if projection
            && let Some(baseline) = self
                .publication
                .live_projection_baseline(session_id.as_str())
        {
            observation.projections = Some(crate::units::u003::wire::SessionProjectionBaseline {
                as_of_seq: baseline.as_of_seq,
                values: baseline.values,
            });
        }
        Ok(observation)
    }

    fn subscribe_events(
        &self,
        session_id: &crate::units::u003::wire::SessionId,
        signal: &CancelToken,
    ) -> WebEventReceiver {
        self.inner.subscribe_events(session_id, signal)
    }

    fn streams_listener(&self) -> Arc<SessionAssistantStreamsListener> {
        self.inner.streams_listener()
    }
}

/// Owns the registry subscriptions through which the canonical registry is
/// published by the shipped Host control stream. Dropping this object removes
/// the subscription; `ListenerBuffer` consumers own their own filtered
/// subscriptions and remove them on disposal.
pub struct SessionProjectionPublication {
    runtime: Arc<SessionProjectionRuntime>,
    controller: Arc<SessionControlController>,
    subscription: usize,
}

impl SessionProjectionPublication {
    /// Compose one projection runtime with one Host-wide control controller.
    pub fn new(runtime: Arc<SessionProjectionRuntime>) -> Arc<Self> {
        let source = Arc::new(RuntimeControlProjectionSource::new(runtime.clone()));
        let controller = Arc::new(SessionControlController::new(source));
        let runtime_weak = Arc::downgrade(&runtime);
        let controller_weak: Weak<SessionControlController> = Arc::downgrade(&controller);
        let subscription =
            runtime
                .registry()
                .on_event_change(Box::new(move |token, changes, seq| {
                    let (Some(runtime), Some(controller)) =
                        (runtime_weak.upgrade(), controller_weak.upgrade())
                    else {
                        return;
                    };
                    let Some(facade) = facade_for_token(runtime.as_ref(), token) else {
                        return;
                    };
                    controller.broadcast_projection(
                        facade.session().id().as_str().to_owned(),
                        seq,
                        projection_changes(changes),
                    );
                }));
        Arc::new(Self {
            runtime,
            controller,
            subscription,
        })
    }

    /// The Host-wide control controller whose opening frame is the exact
    /// live-session projection baseline and whose subsequent projection frames
    /// are registry event-level changes.
    pub fn controller(&self) -> Arc<SessionControlController> {
        self.controller.clone()
    }

    /// Exact live projection read used by Remote `session/projections` and
    /// opening follow snapshots. `None` means the Session is not attached, so
    /// the history controller must follow its passive/persisted path.
    pub fn live_projection_baseline(&self, session_id: &str) -> Option<SessionProjectionBaseline> {
        let facade = self
            .runtime
            .attached_facades()
            .into_iter()
            .find(|facade| facade.session().id().as_str() == session_id)?;
        let snapshot = self.runtime.registry().snapshot(facade.as_ref(), None);
        Some(SessionProjectionBaseline {
            as_of_seq: snapshot.as_of_seq,
            values: snapshot.values.into_iter().collect::<BTreeMap<_, _>>(),
        })
    }

    /// Sequenced summary hints for one attached Session. Values are selected
    /// through the registry's declared summary keys rather than hard-coded in
    /// the API layer, so non-summary folds stay out of list rows exactly as
    /// their owner registrations declare.
    pub fn summary_hints(&self, session_id: &str) -> Option<SessionProjectionHints> {
        let facade = self
            .runtime
            .attached_facades()
            .into_iter()
            .find(|facade| facade.session().id().as_str() == session_id)?;
        let keys = self
            .runtime
            .registry()
            .summary_keys()
            .into_iter()
            .collect::<HashSet<_>>();
        let snapshot = self
            .runtime
            .registry()
            .snapshot(facade.as_ref(), Some(&keys));
        Some(SessionProjectionHints {
            kind: ProjectionHintKind::Sequenced,
            as_of_seq: snapshot.as_of_seq,
            values: snapshot.values.into_iter().collect::<BTreeMap<_, _>>(),
        })
    }

    /// Open one filtered per-Session projection listener. Consumers dispose
    /// the returned buffer; disposal removes the registry subscription, so
    /// listener memory is bounded by active Remote subscriptions rather than
    /// the Host lifetime.
    pub fn projection_listener(&self, session_id: &str) -> ListenerBuffer<SessionProjectionFrame> {
        let buffer = ListenerBuffer::new();
        let input = buffer.create_input(|(seq, changes): (i64, Vec<ProjectionChange>)| {
            vec![SessionProjectionFrame::Projection { seq, changes }]
        });
        let runtime = Arc::downgrade(&self.runtime);
        let wanted = session_id.to_owned();
        let subscription =
            self.runtime
                .registry()
                .on_event_change(Box::new(move |token, changes, seq| {
                    let Some(runtime) = runtime.upgrade() else {
                        return;
                    };
                    let Some(facade) = facade_for_token(runtime.as_ref(), token) else {
                        return;
                    };
                    if facade.session().id().as_str() == wanted {
                        input.append((seq, projection_changes(changes)));
                    }
                }));
        let registry = self.runtime.registry().clone();
        buffer.own(move || registry.remove_on_event_change(subscription));
        buffer
    }
}

impl Drop for SessionProjectionPublication {
    fn drop(&mut self) {
        self.runtime
            .registry()
            .remove_on_event_change(self.subscription);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u002::wire::SessionControlFrame;
    use dsh_core::events::SESSION_FORMAT_VERSION;
    use dsh_core::ids::SessionId;
    use dsh_core::session_header::SessionHeader;
    use dsh_core_session::units::u023a::{LiveSession, SessionEventInput};
    use dsh_prelude::serde_json::json;

    fn header(id: &str) -> SessionHeader {
        SessionHeader {
            version: SESSION_FORMAT_VERSION,
            id: SessionId::from(id),
            created_at: 1_000,
            is_seeded: false,
            cwd: None,
            parent_session: None,
            origin: None,
            delegation_depth: None,
            agent_preset: None,
        }
    }

    fn input(kind: &str, data: Value) -> SessionEventInput {
        SessionEventInput {
            kind: kind.to_owned(),
            data,
            surface_op: Some(json!("append")),
            source_event_seqs: None,
            ignorable: None,
            time: Some(2_000),
        }
    }

    #[test]
    fn shipped_composition_registers_all_publication_folds() {
        let runtime = SessionProjectionRuntime::new();
        let keys = register_shipped_projection_units(runtime.as_ref()).expect("register");
        assert_eq!(
            keys,
            vec![
                "todos",
                "turnOutline",
                "sessionStats",
                "timeline",
                "tokenUsage",
                "sessionListMetadata"
            ]
        );
    }

    #[test]
    fn control_baseline_and_frames_publish_registered_projection_values() {
        let runtime = SessionProjectionRuntime::new();
        register_shipped_projection_units(runtime.as_ref()).expect("register");
        let session = LiveSession::new(header("publication-session"), Vec::new()).expect("session");
        runtime.attach_retained(&session);
        let publication = SessionProjectionPublication::new(runtime.clone());
        let mut control = publication.controller().control();

        let baseline = control.try_recv().expect("baseline");
        let SessionControlFrame::Baseline { value } = baseline else {
            panic!("first control frame must be baseline");
        };
        let values = &value.projections["publication-session"].values;
        for key in [
            "todos",
            "turnOutline",
            "sessionStats",
            "timeline",
            "tokenUsage",
            "sessionListMetadata",
        ] {
            assert!(values.contains_key(key), "missing baseline key {key}");
        }

        session
            .append(input(
                "user/message",
                json!({
                    "id": "u1",
                    "role": "user",
                    "source": { "kind": "user" },
                    "content": [{ "type": "text", "text": "hello" }]
                }),
            ))
            .expect("append");
        let frame = control.try_recv().expect("projection frame");
        let SessionControlFrame::Projection {
            session_id,
            seq,
            changes,
        } = frame
        else {
            panic!("second control frame must be projection");
        };
        assert_eq!(session_id, "publication-session");
        assert_eq!(seq, 0);
        assert!(
            changes
                .iter()
                .any(|change| change.key == "sessionListMetadata")
        );
        let hints = publication
            .summary_hints("publication-session")
            .expect("live summary hints");
        assert_eq!(hints.kind, ProjectionHintKind::Sequenced);
        assert_eq!(hints.as_of_seq, 0);
        assert_eq!(
            hints.values["sessionListMetadata"]["lastPromptAt"],
            json!(2_000)
        );
    }

    #[test]
    fn detach_removes_facade_and_projection_state() {
        let runtime = SessionProjectionRuntime::new();
        register_shipped_projection_units(runtime.as_ref()).expect("register");
        let session = LiveSession::new(header("detach-session"), Vec::new()).expect("session");
        runtime.attach_retained(&session);
        let facade = runtime.facade_of(&session.id()).expect("facade");
        runtime.detach(&session.id());
        assert!(runtime.facade_of(&session.id()).is_none());
        assert!(
            !runtime.registry().has_session(facade.as_ref()),
            "detaching must drop every per-session projection cell"
        );
        assert!(
            !runtime
                .attached_facades()
                .iter()
                .any(|facade| facade.session().id() == session.id())
        );
    }
}
