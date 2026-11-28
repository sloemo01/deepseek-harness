//! Fork orchestration for one viewer: ceiling decisions, child preparation, replay, and branch facts.
//!
//! The owner's own fork runs unchanged through the gateway. This module decides whether it may
//! run at all, records the child under the logical request so a retry replays it, and records the
//! child before anything can prompt it. Concrete host services enter through narrow async facades;
//! no Electron, Typert, or React type is needed here.

use std::{collections::HashMap, sync::Arc};

use async_trait::async_trait;
use dsh_experimental_liveshare_protocol::units::u083a::{
    IdentityTriple, ShareRpcActor, identity_key_of,
};
use futures::{Stream, StreamExt};
use serde_json::{Map, Value, json};
use tokio::sync::{Mutex, Notify};
use tokio_util::sync::CancellationToken;

use crate::units::u049d::{
    ForkCreator, ForkDecision, ForkOperation, ForkPromptDecision, ForkPromptRefusal, ForkRecord,
    ForkRegistry, ForkRequest, ViewerSessionMode, decide_fork, iso_now,
};
use crate::units::u061a::{
    FORK_LINEAGE_KEY, ForkLineage, ViewerAnswer, fork_lineage_value, viewer_request_target,
};

use super::ViewerLifecycle;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|time| time.as_millis() as i64)
        .unwrap_or(0)
}

fn actor_creator(actor: &ShareRpcActor) -> ForkCreator {
    ForkCreator {
        provider_id: actor.provider_id.clone(),
        tenant_id: actor.tenant_id.clone(),
        subject_id: actor.subject_id.clone(),
    }
}

fn creator_identity_key(creator: &ForkCreator) -> String {
    identity_key_of(&IdentityTriple {
        provider_id: creator.provider_id.clone(),
        tenant_id: creator.tenant_id.clone(),
        subject_id: creator.subject_id.clone(),
    })
}

fn actor_identity_key(actor: &ShareRpcActor) -> String {
    identity_key_of(&IdentityTriple {
        provider_id: actor.provider_id.clone(),
        tenant_id: actor.tenant_id.clone(),
        subject_id: actor.subject_id.clone(),
    })
}

/// Release callback for one installed child ceiling.
pub type EnforcementRelease = Arc<dyn Fn() + Send + Sync>;

/// Host services one fork request reads. Optional TypeScript dependency members are represented
/// by default methods that perform no additional work.
#[async_trait]
pub trait ViewerForkHost: Send + Sync {
    /// Share facts a fork decision needs, as the owner host holds them.
    fn fork_state_of(&self, _share_id: &str) -> Option<crate::units::u049d::ForkShareState> {
        None
    }
    /// Forked children this host created.
    fn forks(&self) -> Option<Arc<ForkRegistry>> {
        None
    }
    /// Activate one cold child through the composition.
    async fn prepare_child(&self, _child_session_id: &str) -> Result<(), String> {
        Ok(())
    }
    /// Install one child's execution ceiling. Returning `None` means no enforcement was installed.
    async fn enforce_child(
        &self,
        _child_session_id: &str,
        _write: bool,
    ) -> Result<Option<EnforcementRelease>, String> {
        Ok(None)
    }
    /// Report that a fork changed `share-viewer` policy bindings.
    fn access_changed(&self) {}
}

/// Dispatch facade a fork uses for the owner's own unchanged fork call.
#[async_trait]
pub trait ViewerForkDispatch: Send + Sync {
    async fn dispatch_call(
        &self,
        path: &str,
        body: Value,
        share_id: &str,
        actor: &ShareRpcActor,
        signal: Option<CancellationToken>,
    ) -> ViewerAnswer;
}

/// The correlation id of one request envelope, when it carries one.
pub fn requested_rpc_id(envelope: &Value) -> Option<String> {
    envelope
        .as_object()
        .and_then(|object| object.get("rpcId"))
        .and_then(Value::as_str)
        .filter(|rpc_id| !rpc_id.is_empty())
        .map(str::to_owned)
}

/// Identity of one logical fork request supplied by the caller. An `rpcId` is an operation id
/// namespaced as `rpc:<id>`, exactly as the TypeScript dispatch helper does.
pub fn requested_operation_id(envelope: &Value) -> Option<String> {
    if let Some(explicit) = viewer_request_target(envelope)
        .and_then(|request| request.get("operationId"))
        .and_then(Value::as_str)
        .filter(|operation| !operation.is_empty())
    {
        return Some(explicit.to_owned());
    }
    requested_rpc_id(envelope).map(|rpc_id| format!("rpc:{rpc_id}"))
}

/// The completed-history prefix one fork request asks its child to branch from.
pub fn requested_boundary(envelope: &Value) -> Option<u64> {
    let value = viewer_request_target(envelope)?.get("atSeq")?;
    let boundary = value.as_u64()?;
    (boundary <= 9_007_199_254_740_991).then_some(boundary)
}

/// The Session one prompt, cancel, or fork envelope names.
pub fn requested_session_id(envelope: &Value) -> Option<String> {
    viewer_request_target(envelope)?
        .get("sessionId")
        .and_then(Value::as_str)
        .filter(|session_id| !session_id.is_empty())
        .map(str::to_owned)
}

/// Stable key for one fork attempt, so a retry lands on the same boundary instead of a new child.
pub fn fork_request_key(
    share_id: &str,
    actor: &ShareRpcActor,
    source_session_id: &str,
    at_seq: Option<u64>,
) -> String {
    [
        share_id,
        &actor.provider_id,
        &actor.tenant_id,
        &actor.subject_id,
        source_session_id,
        &at_seq.map_or_else(|| "end".to_owned(), |boundary| boundary.to_string()),
    ]
    .join("\0")
}

/// Identity of one logical fork request, or `None` when the caller named no operation. The NUL
/// separator is not an id character in any field, so fields cannot collide.
pub fn fork_operation_identity(
    share_id: &str,
    actor: &ShareRpcActor,
    source_session_id: &str,
    operation_id: Option<&str>,
) -> Option<String> {
    operation_id.map(|operation| {
        [
            &actor.provider_id,
            &actor.tenant_id,
            &actor.subject_id,
            share_id,
            source_session_id,
            operation,
        ]
        .join("\0")
    })
}

/// Whether one fork envelope names a child identity itself.
pub fn names_fork_child_session_id(envelope: &Value) -> bool {
    viewer_request_target(envelope)
        .and_then(|request| request.get("childSessionId"))
        .and_then(Value::as_str)
        .is_some_and(|child| !child.is_empty())
}

/// Re-wrap a recorded answer for the request replaying it. Everything the owner said about the
/// child is kept; only a correlation id the recorded body carries is replaced.
pub fn correlate_fork_answer(recorded: &Value, rpc_id: Option<&str>) -> Value {
    let Some(rpc_id) = rpc_id else {
        return recorded.clone();
    };
    let Some(object) = recorded.as_object() else {
        return recorded.clone();
    };
    if !object.contains_key("rpcId") {
        return recorded.clone();
    }
    let mut correlated = object.clone();
    correlated.insert("rpcId".to_owned(), Value::String(rpc_id.to_owned()));
    Value::Object(correlated)
}

/// The conflict answer when one operation id names a boundary its earlier request did not.
pub fn fork_operation_conflict() -> ViewerAnswer {
    ViewerAnswer::new(
        409,
        json!({
            "error":"fork-operation-conflict",
            "message":"this request already created a fork at another boundary",
        }),
    )
}

/// The answer for a fork whose child was created but could not be given read-only limits.
pub fn fork_enforcement_failed(child_session_id: &str) -> ViewerAnswer {
    ViewerAnswer::new(
        503,
        json!({
            "error":"fork-enforcement-failed",
            "message":format!("fork {child_session_id} was created without read-only limits and cannot be driven"),
            "sessionId":child_session_id,
        }),
    )
}

/// Read the child session id out of the owner's fork answer.
pub fn forked_session_id(answer: &ViewerAnswer) -> Option<String> {
    if answer.status != 200 {
        return None;
    }
    let result = answer.body.as_object()?.get("result")?.as_object()?;
    if result.get("ok") != Some(&Value::Bool(true)) {
        return None;
    }
    result
        .get("value")?
        .as_object()?
        .get("sessionId")
        .and_then(Value::as_str)
        .filter(|session_id| !session_id.is_empty())
        .map(str::to_owned)
}

struct InFlightFork {
    boundary: u64,
    answer: Mutex<Option<ViewerAnswer>>,
    notify: Notify,
}

#[derive(Default)]
struct ViewerForkState {
    in_flight: HashMap<String, Arc<InFlightFork>>,
}

/// Fork orchestration one viewer reader exposes.
#[derive(Clone)]
pub struct ViewerFork {
    host: Arc<dyn ViewerForkHost>,
    lifecycle: ViewerLifecycle,
    dispatch: Arc<dyn ViewerForkDispatch>,
    state: Arc<Mutex<ViewerForkState>>,
}

impl ViewerFork {
    pub fn new(
        host: Arc<dyn ViewerForkHost>,
        lifecycle: ViewerLifecycle,
        dispatch: Arc<dyn ViewerForkDispatch>,
    ) -> Self {
        Self {
            host,
            lifecycle,
            dispatch,
            state: Arc::new(Mutex::new(ViewerForkState::default())),
        }
    }

    /// Activate one cold child through the composition, then decide again. Activation failure is
    /// its own refusal rather than the generic missing-limit code.
    pub async fn prepare_cold_child(
        &self,
        child_session_id: &str,
        viewer: &ShareRpcActor,
        previous: ForkPromptDecision,
    ) -> ForkPromptDecision {
        if let Err(error) = self.host.prepare_child(child_session_id).await {
            return ForkPromptDecision::Refused {
                code: ForkPromptRefusal::PrepareFailed,
                message: format!("preparing this fork failed: {error}"),
            };
        }
        self.host
            .forks()
            .map(|forks| forks.allows_prompt(child_session_id, &actor_creator(viewer)))
            .unwrap_or(previous)
    }

    async fn create_fork(
        &self,
        share_id: &str,
        path: &str,
        body: Value,
        actor: ShareRpcActor,
        signal: Option<CancellationToken>,
        share: crate::units::u049d::ForkShareState,
        source_session_id: &str,
        boundary: u64,
        identity: Option<String>,
    ) -> ViewerAnswer {
        if let Some(identity) = identity.as_deref()
            && let Some(forks) = self.host.forks()
            && let Err(error) = forks.reserve_operation(identity, boundary).await
        {
            eprintln!(
                "[liveshare] fork operation reservation failed share={share_id} error={error}"
            );
        }
        let answer = self
            .dispatch
            .dispatch_call(path, body, share_id, &actor, signal)
            .await;
        let Some(child_session_id) = forked_session_id(&answer) else {
            return answer;
        };
        if let Some(forks) = self.host.forks() {
            let record = ForkRecord {
                child_session_id: child_session_id.clone(),
                share_id: share_id.to_owned(),
                source_session_id: source_session_id.to_owned(),
                boundary,
                creator: actor_creator(&actor),
                created_at: iso_now(),
                revoked_at: None,
            };
            if let Err(error) = forks.record(record).await {
                eprintln!(
                    "[liveshare] fork record failed share={share_id} child={child_session_id} error={error}"
                );
            }
        }
        self.host.access_changed();
        let write = share.session_mode == Some(ViewerSessionMode::Write);
        let installed = match self.host.enforce_child(&child_session_id, write).await {
            Ok(installed) => installed,
            Err(error) => {
                eprintln!(
                    "[liveshare] fork limits failed share={share_id} child={child_session_id} viewer={} error={error}",
                    actor.subject_id
                );
                None
            }
        };
        if let Some(release) = installed.clone() {
            self.lifecycle.hold_enforcement(&child_session_id, release);
        }
        let ready = installed.is_some();
        if let Some(identity) = identity.as_deref()
            && let Some(forks) = self.host.forks()
        {
            let failure = if ready {
                Value::Null
            } else {
                fork_enforcement_failed(&child_session_id).body
            };
            let operation = ForkOperation {
                key: identity.to_owned(),
                child_session_id: child_session_id.clone(),
                boundary,
                ready,
                status: if ready { answer.status } else { 503 },
                body: if ready { answer.body.clone() } else { failure },
            };
            if let Err(error) = forks.record_operation(operation).await {
                eprintln!(
                    "[liveshare] fork operation record failed share={share_id} child={child_session_id} error={error}"
                );
            }
        }
        if !ready {
            return fork_enforcement_failed(&child_session_id);
        }
        eprintln!(
            "[liveshare] fork created share={share_id} child={child_session_id} boundary={boundary} viewer={}",
            actor.subject_id
        );
        answer
    }

    async fn wait_in_flight(in_flight: Arc<InFlightFork>) -> ViewerAnswer {
        loop {
            let notified = in_flight.notify.notified();
            if let Some(answer) = in_flight.answer.lock().await.clone() {
                return answer;
            }
            notified.await;
        }
    }

    /// Answer one fork request from a viewer.
    pub async fn answer_fork(
        &self,
        share_id: &str,
        path: &str,
        body: Value,
        actor: ShareRpcActor,
        signal: Option<CancellationToken>,
    ) -> ViewerAnswer {
        let Some(share) = self.host.fork_state_of(share_id) else {
            return ViewerAnswer::new(404, json!({"error":"share-not-found"}));
        };
        if let Some(refusal) = self.lifecycle.share_refusal(share_id, &actor) {
            return refusal;
        }
        let Some(source_session_id) = requested_session_id(&body) else {
            return ViewerAnswer::new(
                400,
                json!({
                    "error":"fork-session-required",
                    "message":"a fork request must name the session it branches from",
                }),
            );
        };
        let at_seq = requested_boundary(&body);
        let request = ForkRequest {
            share_id: share_id.to_owned(),
            source_session_id: source_session_id.clone(),
            at_seq,
            request_key: fork_request_key(share_id, &actor, &source_session_id, at_seq),
        };
        let decision = decide_fork(Some(&share), &request, now_ms());
        let boundary = match decision {
            ForkDecision::Allowed { boundary, .. } => boundary,
            ForkDecision::Refused { code, message } => {
                eprintln!(
                    "[liveshare] fork refused share={share_id} code={} source={source_session_id} viewer={}",
                    code.as_str(),
                    actor.subject_id
                );
                return ViewerAnswer::new(403, json!({"error":code.as_str(),"message":message}));
            }
        };
        let operation = requested_operation_id(&body);
        let identity =
            fork_operation_identity(share_id, &actor, &source_session_id, operation.as_deref());
        if identity.is_none() && names_fork_child_session_id(&body) {
            return ViewerAnswer::new(
                403,
                json!({
                    "error":"fork-identity-required",
                    "message":"naming a fork child requires an rpcId or operationId",
                }),
            );
        }
        if let Some(identity) = identity.as_deref() {
            let existing = { self.state.lock().await.in_flight.get(identity).cloned() };
            if let Some(pending) = existing {
                if pending.boundary != boundary {
                    return fork_operation_conflict();
                }
                let answer = Self::wait_in_flight(pending).await;
                return ViewerAnswer::new(
                    answer.status,
                    correlate_fork_answer(&answer.body, requested_rpc_id(&body).as_deref()),
                );
            }
            if let Some(forks) = self.host.forks()
                && let Some(settled) = forks.operation_of(identity)
            {
                if settled.boundary != boundary {
                    return fork_operation_conflict();
                }
                if !settled.child_session_id.is_empty() {
                    return if settled.ready {
                        ViewerAnswer::new(
                            settled.status,
                            correlate_fork_answer(
                                &settled.body,
                                requested_rpc_id(&body).as_deref(),
                            ),
                        )
                    } else {
                        fork_enforcement_failed(&settled.child_session_id)
                    };
                }
            }
        }

        let Some(identity) = identity else {
            return self
                .create_fork(
                    share_id,
                    path,
                    body,
                    actor,
                    signal,
                    share,
                    &source_session_id,
                    boundary,
                    None,
                )
                .await;
        };
        let in_flight = Arc::new(InFlightFork {
            boundary,
            answer: Mutex::new(None),
            notify: Notify::new(),
        });
        {
            let mut state = self.state.lock().await;
            if let Some(existing) = state.in_flight.get(&identity).cloned() {
                drop(state);
                if existing.boundary != boundary {
                    return fork_operation_conflict();
                }
                let answer = Self::wait_in_flight(existing).await;
                return ViewerAnswer::new(
                    answer.status,
                    correlate_fork_answer(&answer.body, requested_rpc_id(&body).as_deref()),
                );
            }
            state.in_flight.insert(identity.clone(), in_flight.clone());
        }
        let answer = self
            .create_fork(
                share_id,
                path,
                body,
                actor,
                signal,
                share,
                &source_session_id,
                boundary,
                Some(identity.clone()),
            )
            .await;
        *in_flight.answer.lock().await = Some(answer.clone());
        in_flight.notify.notify_waiters();
        self.state.lock().await.in_flight.remove(&identity);
        answer
    }

    /// Branch facts one reader was given for one Session, or `None` when it is not that reader's
    /// branch. The whole provider/tenant/subject key decides it.
    pub fn lineage_for(
        &self,
        share_id: &str,
        session_id: &str,
        actor: &ShareRpcActor,
    ) -> Option<ForkLineage> {
        let forks = self.host.forks()?;
        let child = forks.find(session_id)?;
        if child.share_id != share_id {
            return None;
        }
        if creator_identity_key(&child.creator) != actor_identity_key(actor) {
            return None;
        }
        Some(fork_lineage_value(child.source_session_id))
    }

    /// Add this reader's branch facts to its own forks in one `session/list` answer.
    pub fn annotate_session_list(
        &self,
        answer: &ViewerAnswer,
        share_id: &str,
        actor: &ShareRpcActor,
    ) -> ViewerAnswer {
        if answer.status != 200 {
            return answer.clone();
        }
        let Some(body) = answer.body.as_object() else {
            return answer.clone();
        };
        let Some(result) = body.get("result").and_then(Value::as_object) else {
            return answer.clone();
        };
        if result.get("ok") != Some(&Value::Bool(true)) {
            return answer.clone();
        }
        let Some(value) = result.get("value").and_then(Value::as_object) else {
            return answer.clone();
        };
        let Some(items) = value.get("items").and_then(Value::as_array) else {
            return answer.clone();
        };
        let annotated_items: Vec<Value> = items
            .iter()
            .map(|item| {
                let Some(object) = item.as_object() else {
                    return item.clone();
                };
                let Some(session_id) = object.get("sessionId").and_then(Value::as_str) else {
                    return item.clone();
                };
                let Some(lineage) = self.lineage_for(share_id, session_id, actor) else {
                    return item.clone();
                };
                let mut annotated = object.clone();
                annotated.insert(
                    "projections".to_owned(),
                    list_hints_with_fork_lineage(object.get("projections"), &lineage),
                );
                Value::Object(annotated)
            })
            .collect();
        let mut annotated_value = value.clone();
        annotated_value.insert("items".to_owned(), Value::Array(annotated_items));
        let mut annotated_result = result.clone();
        annotated_result.insert("value".to_owned(), Value::Object(annotated_value));
        let mut annotated_body = body.clone();
        annotated_body.insert("result".to_owned(), Value::Object(annotated_result));
        ViewerAnswer::new(answer.status, Value::Object(annotated_body))
    }

    /// One owner answer with branch facts added to its page projection block.
    pub fn with_lineage_answer(
        &self,
        answer: &ViewerAnswer,
        lineage: &ForkLineage,
    ) -> ViewerAnswer {
        with_fork_lineage_answer(answer, lineage)
    }
}

/// One owner projection block with branch facts added to its values.
pub fn with_fork_lineage_values(block: Option<&Value>, lineage: &ForkLineage) -> Value {
    let mut record = block
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let as_of_seq = record
        .get("asOfSeq")
        .filter(|value| value.is_number())
        .cloned()
        .unwrap_or_else(|| Value::Number(0.into()));
    let mut values = record
        .get("values")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    values.insert(
        FORK_LINEAGE_KEY.to_owned(),
        serde_json::to_value(lineage).unwrap_or(Value::Null),
    );
    record.insert("asOfSeq".to_owned(), as_of_seq);
    record.insert("values".to_owned(), Value::Object(values));
    Value::Object(record)
}

/// One session list row's projection hints with branch facts this reader was given.
pub fn list_hints_with_fork_lineage(block: Option<&Value>, lineage: &ForkLineage) -> Value {
    let mut value = with_fork_lineage_values(block, lineage)
        .as_object()
        .cloned()
        .unwrap_or_default();
    let kind = block
        .and_then(Value::as_object)
        .and_then(|record| record.get("kind"))
        .and_then(Value::as_str)
        .filter(|kind| *kind == "sequenced")
        .unwrap_or("cached");
    value.insert("kind".to_owned(), Value::String(kind.to_owned()));
    Value::Object(value)
}

/// One owner answer with branch facts added to its page's projection block.
pub fn with_fork_lineage_answer(answer: &ViewerAnswer, lineage: &ForkLineage) -> ViewerAnswer {
    if answer.status != 200 {
        return answer.clone();
    }
    let Some(body) = answer.body.as_object() else {
        return answer.clone();
    };
    let Some(result) = body.get("result").and_then(Value::as_object) else {
        return answer.clone();
    };
    if result.get("ok") != Some(&Value::Bool(true)) {
        return answer.clone();
    }
    let Some(value) = result.get("value").and_then(Value::as_object) else {
        return answer.clone();
    };
    let mut annotated_value = value.clone();
    annotated_value.insert(
        "projections".to_owned(),
        with_fork_lineage_values(value.get("projections"), lineage),
    );
    let mut annotated_result = result.clone();
    annotated_result.insert("value".to_owned(), Value::Object(annotated_value));
    let mut annotated_body = body.clone();
    annotated_body.insert("result".to_owned(), Value::Object(annotated_result));
    ViewerAnswer::new(answer.status, Value::Object(annotated_body))
}

fn annotate_follow_frame(
    frame: &Value,
    requested: Option<&str>,
    lineage_of: &dyn Fn(&str) -> Option<ForkLineage>,
) -> Value {
    let Some(object) = frame.as_object() else {
        return frame.clone();
    };
    let lineage = requested.and_then(|session_id| lineage_of(session_id));
    if object.get("type").and_then(Value::as_str) != Some("snapshot") || lineage.is_none() {
        return frame.clone();
    }
    let mut annotated = object.clone();
    annotated.insert(
        "projections".to_owned(),
        with_fork_lineage_values(object.get("projections"), lineage.as_ref().unwrap()),
    );
    Value::Object(annotated)
}

fn annotate_control_frame(
    frame: &Value,
    lineage_of: &dyn Fn(&str) -> Option<ForkLineage>,
) -> Value {
    let Some(object) = frame.as_object() else {
        return frame.clone();
    };
    if object.get("type").and_then(Value::as_str) != Some("baseline") {
        return frame.clone();
    }
    let Some(value) = object.get("value").and_then(Value::as_object) else {
        return frame.clone();
    };
    let Some(projections) = value.get("projections").and_then(Value::as_object) else {
        return frame.clone();
    };
    let mut annotated_projections = Map::new();
    for (session_id, block) in projections {
        annotated_projections.insert(
            session_id.clone(),
            lineage_of(session_id).map_or_else(
                || block.clone(),
                |lineage| with_fork_lineage_values(Some(block), &lineage),
            ),
        );
    }
    let mut annotated_value = value.clone();
    annotated_value.insert(
        "projections".to_owned(),
        Value::Object(annotated_projections),
    );
    let mut annotated = object.clone();
    annotated.insert("value".to_owned(), Value::Object(annotated_value));
    Value::Object(annotated)
}

/// Add branch facts wherever a relayed stream carries a projection block.
pub fn with_fork_lineage_frames<S, F>(
    values: S,
    endpoint: impl Into<String>,
    requested: Option<String>,
    lineage_of: F,
) -> impl Stream<Item = Value>
where
    S: Stream<Item = Value>,
    F: Fn(&str) -> Option<ForkLineage>,
{
    let endpoint = endpoint.into();
    values.map(move |frame| {
        if endpoint == "session/follow" {
            annotate_follow_frame(&frame, requested.as_deref(), &lineage_of)
        } else {
            annotate_control_frame(&frame, &lineage_of)
        }
    })
}

/// Build the fork orchestration for one viewer reader.
pub fn create_viewer_fork(
    host: Arc<dyn ViewerForkHost>,
    lifecycle: ViewerLifecycle,
    dispatch: Arc<dyn ViewerForkDispatch>,
) -> ViewerFork {
    ViewerFork::new(host, lifecycle, dispatch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_helpers_read_the_unwrapped_record() {
        let body = json!({"rpcId":"r1","payload":{"args":{"request":{"sessionId":"s","atSeq":4,"operationId":"op"}}}});
        assert_eq!(requested_session_id(&body).as_deref(), Some("s"));
        assert_eq!(requested_boundary(&body), Some(4));
        assert_eq!(requested_operation_id(&body).as_deref(), Some("op"));
        let without_operation = json!({"rpcId":"r1","payload":{"sessionId":"s"}});
        assert_eq!(
            requested_operation_id(&without_operation).as_deref(),
            Some("rpc:r1")
        );
    }

    #[test]
    fn correlation_replaces_only_an_existing_rpc_id() {
        let recorded = json!({"rpcId":"old","result":{}});
        assert_eq!(
            correlate_fork_answer(&recorded, Some("new")),
            json!({"rpcId":"new","result":{}})
        );
        let without = json!({"result":{}});
        assert_eq!(correlate_fork_answer(&without, Some("new")), without);
    }

    #[test]
    fn forked_session_id_requires_the_full_success_shape() {
        let answer = ViewerAnswer::new(
            200,
            json!({"result":{"ok":true,"value":{"sessionId":"child"}}}),
        );
        assert_eq!(forked_session_id(&answer).as_deref(), Some("child"));
        let failure = ViewerAnswer::new(200, json!({"result":{"ok":false}}));
        assert_eq!(forked_session_id(&failure), None);
    }

    #[test]
    fn lineage_projection_values_preserve_existing_block() {
        let lineage = fork_lineage_value("source");
        let block = json!({"kind":"sequenced","asOfSeq":7,"values":{"other":1}});
        let hints = list_hints_with_fork_lineage(Some(&block), &lineage);
        assert_eq!(hints["kind"], "sequenced");
        assert_eq!(hints["asOfSeq"], 7);
        assert_eq!(hints["values"]["other"], 1);
        assert_eq!(
            hints["values"][FORK_LINEAGE_KEY]["sourceSessionId"],
            "source"
        );
    }

    #[test]
    fn enforcement_failure_names_the_child() {
        let answer = fork_enforcement_failed("child");
        assert_eq!(answer.status, 503);
        assert_eq!(answer.body["error"], "fork-enforcement-failed");
        assert_eq!(answer.body["sessionId"], "child");
    }
}
