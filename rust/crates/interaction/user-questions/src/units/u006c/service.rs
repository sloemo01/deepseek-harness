//! `ctx.userQuestions`: validation, timed foreground waits, scoped answerer composition,
//! and late-reply reservation semantics.
//!
//! Cordis plugin registration, Typert remoting, Agent inbox ownership, and the
//! complete Session projection registry are cross-lane seams. This module implements
//! every user-questions-owned decision against the narrow facades in `facades.rs`;
//! it does not duplicate those other owners.

use dsh_core::events::EventEnvelope;
use dsh_core::ids::{AgentId, SessionId, ToolCallId};
use futures::stream::{self, Stream};
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};

use crate::units::u006c::error::{
    ErrorFacts, ProviderFailure, UserQuestionError, UserQuestionServiceError, aborted_question,
};
use crate::units::u006c::facades::{
    AgentRuntime, AnswerFuture, AskUserQuestionRequest, LiveAgentRegistry, UserQuestionAnswerer,
    UserQuestionProjectionStore,
};
use crate::units::u006c::signal::AbortSignal;
use crate::units::u006c::timed_wait::{TimedQuestionWait, WaitFrame};
use crate::units::u006c::types::{
    AskUserQuestionAnswer, AskUserQuestionIntent, AskUserQuestionItem, AskUserQuestionWait,
    ContentBlock, MessageSource, TimedUserQuestionResult, UserMessage, UserQuestionState,
    create_user_message,
};

const MAX_PLATFORM_TIMER_MS: f64 = 2_147_483_647.0;

/// Empty plugin configuration declared by the TypeScript service (`z.object({})`).
/// Unknown config keys are ignored by the source schema and therefore by this native shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UserQuestionServiceConfig {}

/// Cordis service name exposed by the TypeScript plugin.
pub const USER_QUESTIONS_SERVICE_NAME: &str = "userQuestions";

#[derive(Clone, Debug)]
struct QueuedReply {
    message_id: String,
    claimed_turn: Option<u64>,
}

struct RegisteredAnswerer {
    id: u64,
    scope: Option<AgentId>,
    answerer: Arc<dyn UserQuestionAnswerer>,
}

struct ServiceInner {
    agents: Option<Arc<LiveAgentRegistry>>,
    projections: Option<Arc<UserQuestionProjectionStore>>,
    answerers: RwLock<Vec<RegisteredAnswerer>>,
    next_answerer_registration: AtomicU64,
    waits: Mutex<HashMap<AgentId, HashMap<ToolCallId, TimedQuestionWait>>>,
    queued_replies: Mutex<HashMap<SessionId, HashMap<ToolCallId, QueuedReply>>>,
}

/// Registration handle for one answerer. Dropping it is HMR-safe and idempotent.
pub struct AnswererRegistration {
    service: Weak<ServiceInner>,
    registration: u64,
    active: AtomicBool,
}

impl Drop for AnswererRegistration {
    fn drop(&mut self) {
        if !self.active.swap(false, Ordering::SeqCst) {
            return;
        }
        if let Some(service) = self.service.upgrade()
            && let Ok(mut answerers) = service.answerers.write()
        {
            answerers.retain(|answerer| answerer.id != self.registration);
        }
    }
}

/// User-questions service. Clones share the same live service state.
#[derive(Clone)]
pub struct UserQuestionService {
    inner: Arc<ServiceInner>,
}

impl Default for UserQuestionService {
    fn default() -> Self {
        Self::new(None, None)
    }
}

impl UserQuestionService {
    /// Construct the service over the live-agent registry and projection-store facades.
    /// Passing `None` intentionally models a composition without those plugins: calls
    /// requiring their authority fail or answer `false` exactly as the TypeScript service does.
    pub fn new(
        agents: Option<Arc<LiveAgentRegistry>>,
        projections: Option<Arc<UserQuestionProjectionStore>>,
    ) -> Self {
        Self {
            inner: Arc::new(ServiceInner {
                agents,
                projections,
                answerers: RwLock::new(Vec::new()),
                next_answerer_registration: AtomicU64::new(1),
                waits: Mutex::new(HashMap::new()),
                queued_replies: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// Register a global answerer in waterfall order.
    pub fn register_answerer(
        &self,
        answerer: Arc<dyn UserQuestionAnswerer>,
    ) -> AnswererRegistration {
        self.register_scoped_answerer(None, answerer)
    }

    /// Register an answerer scoped to one agent. The full Cordis lane owns general
    /// scope-target routing; this facade preserves the only routing distinction the
    /// user-questions contract exposes.
    pub fn register_agent_answerer(
        &self,
        agent: AgentId,
        answerer: Arc<dyn UserQuestionAnswerer>,
    ) -> AnswererRegistration {
        self.register_scoped_answerer(Some(agent), answerer)
    }

    fn register_scoped_answerer(
        &self,
        scope: Option<AgentId>,
        answerer: Arc<dyn UserQuestionAnswerer>,
    ) -> AnswererRegistration {
        let registration = self
            .inner
            .next_answerer_registration
            .fetch_add(1, Ordering::SeqCst);
        if let Ok(mut answerers) = self.inner.answerers.write() {
            answerers.push(RegisteredAnswerer {
                id: registration,
                scope,
                answerer,
            });
        }
        AnswererRegistration {
            service: Arc::downgrade(&self.inner),
            registration,
            active: AtomicBool::new(true),
        }
    }

    /// Close every foreground wait when the owning plugin effect is disposed.
    pub fn close(&self) {
        let waits = {
            let Ok(mut waits) = self.inner.waits.lock() else {
                return;
            };
            std::mem::take(&mut *waits)
        };
        let reason = aborted_question(None).facts();
        for (_, calls) in waits {
            for wait in calls.into_values() {
                wait.close(Some(reason.clone()));
            }
        }
    }

    fn assert_live_root(&self, agent: &Arc<dyn AgentRuntime>) -> Result<(), UserQuestionError> {
        let live = self
            .inner
            .agents
            .as_ref()
            .is_some_and(|agents| agents.is_exact_live(agent));
        if !live {
            return Err(UserQuestionError::new(
                "human interaction requires the exact live calling agent when an agent is supplied",
                "CALLER_NOT_LIVE",
            ));
        }
        if agent.is_subagent_origin() {
            return Err(UserQuestionError::new(
                "human interaction is unavailable while the calling agent is owned by another live agent; include the unresolved question or decision in the child agent's final result",
                "DELEGATED_CALLER",
            ));
        }
        Ok(())
    }

    fn release_reply(&self, session: &SessionId, call_id: &ToolCallId, message_id: &str) {
        if let Ok(mut sessions) = self.inner.queued_replies.lock()
            && let Some(calls) = sessions.get_mut(session)
            && calls
                .get(call_id)
                .is_some_and(|reply| reply.message_id == message_id)
        {
            calls.remove(call_id);
        }
    }

    /// Record an `agent/inbox/claimed` fact. Only the first claim for a call reserves it;
    /// reclaiming the same message updates its claimed turn.
    pub fn note_inbox_claimed(&self, session: SessionId, message: &UserMessage, turn: u64) {
        let Some(call_id) = message.source.user_question_call_id() else {
            return;
        };
        if let Ok(mut sessions) = self.inner.queued_replies.lock() {
            let calls = sessions.entry(session).or_default();
            match calls.get_mut(&call_id) {
                None => {
                    calls.insert(
                        call_id,
                        QueuedReply {
                            message_id: message.id.clone(),
                            claimed_turn: Some(turn),
                        },
                    );
                }
                Some(reply) if reply.message_id == message.id => {
                    reply.claimed_turn = Some(turn);
                }
                Some(_) => {}
            }
        }
    }

    /// Record an `agent/inbox/discarded` fact, releasing a matching reservation.
    pub fn note_inbox_discarded(&self, session: SessionId, message: &UserMessage) {
        let Some(call_id) = message.source.user_question_call_id() else {
            return;
        };
        self.release_reply(&session, &call_id, &message.id);
    }

    /// Record the queued-reply effects of one Session event.
    ///
    /// This method deliberately does not feed the projection store: Session events
    /// must reach that store exactly once through its owning integration path.
    pub fn note_session_event(&self, session: SessionId, event: &EventEnvelope) {
        match event.kind.as_str() {
            "user/message" => {
                let Some(source) = event.data.get("source").and_then(Value::as_object) else {
                    return;
                };
                if source.get("kind").and_then(Value::as_str) != Some("user-question-reply") {
                    return;
                }
                let (Some(call_id), Some(message_id)) = (
                    source.get("callId").and_then(Value::as_str),
                    event.data.get("id").and_then(Value::as_str),
                ) else {
                    return;
                };
                self.release_reply(&session, &ToolCallId::from(call_id), message_id);
            }
            "turn/end" => {
                let Some(turn) = event.data.get("turn").and_then(Value::as_u64) else {
                    return;
                };
                if let Ok(mut sessions) = self.inner.queued_replies.lock()
                    && let Some(calls) = sessions.get_mut(&session)
                {
                    calls.retain(|_, reply| reply.claimed_turn != Some(turn));
                }
            }
            _ => {}
        }
    }

    /// Answer a continued question by steering a user message into the live root agent.
    ///
    /// Returns `false` when the projection does not list this call as `continued`.
    /// A well-formed accepted reply remains reserved until admitted, discarded, or
    /// released at the end of the turn that claimed it.
    pub fn answer(
        &self,
        agent: Arc<dyn AgentRuntime>,
        call_id: ToolCallId,
        answer: AskUserQuestionAnswer,
    ) -> Result<bool, UserQuestionServiceError> {
        self.assert_live_root(&agent)?;
        let Some(projections) = &self.inner.projections else {
            return Ok(false);
        };
        let session = agent.session_id();
        let state = projections.state_of(&session);
        let Some(question) = state
            .questions
            .active
            .iter()
            .find(|question| {
                question.call_id == call_id && question.state == UserQuestionState::Continued
            })
            .cloned()
        else {
            return Ok(false);
        };

        if self
            .inner
            .queued_replies
            .lock()
            .ok()
            .and_then(|sessions| {
                sessions
                    .get(&session)
                    .is_some_and(|calls| calls.contains_key(&call_id))
                    .then_some(())
            })
            .is_some()
            || agent.inbox_contains_user_question_reply(&call_id)
        {
            return Err(UserQuestionError::new(
                "a reply is already queued for this question",
                "REPLY_QUEUED",
            )
            .into());
        }

        let mut answered = HashSet::with_capacity(answer.answers.len());
        for item in &answer.answers {
            answered.insert(item.id.as_str());
        }
        if answered.len() != answer.answers.len()
            || question.questions.len() != answer.answers.len()
            || !question
                .questions
                .iter()
                .all(|item| answered.contains(item.id.as_str()))
        {
            return Err(UserQuestionError::new(
                format!(
                    "the answer batch for {} must name each of its {} questions exactly once",
                    call_id,
                    question.questions.len()
                ),
                "BAD_ANSWER",
            )
            .into());
        }

        #[derive(Serialize)]
        struct PendingAnswerPayload<'a> {
            kind: &'static str,
            tool: &'static str,
            #[serde(rename = "callId")]
            call_id: &'a ToolCallId,
            questions: &'a [AskUserQuestionItem],
            answers: &'a [crate::units::u006c::types::AskUserQuestionAnswerItem],
        }

        let payload = PendingAnswerPayload {
            kind: "answer_to_pending_question",
            tool: "ask_user_question",
            call_id: &call_id,
            questions: &question.questions,
            answers: &answer.answers,
        };
        let text = serde_json::to_string(&payload).map_err(|error| {
            UserQuestionError::new(
                format!("failed to serialize user-question reply: {error}"),
                "REPLY_SERIALIZATION",
            )
        })?;
        let message = create_user_message(
            MessageSource::user_question_reply(&call_id),
            vec![ContentBlock::Text { text }],
        );
        if let Ok(mut sessions) = self.inner.queued_replies.lock() {
            sessions.entry(session.clone()).or_default().insert(
                call_id.clone(),
                QueuedReply {
                    message_id: message.id.clone(),
                    claimed_turn: None,
                },
            );
        }
        if let Err(error) = agent.steer(message.clone()) {
            self.release_reply(&session, &call_id, &message.id);
            return Err(UserQuestionServiceError::Other(error));
        }
        Ok(true)
    }

    /// Let one answer UI hold a live timed wait. The stream is empty once no such wait exists.
    pub fn attach_wait(
        &self,
        agent: Arc<dyn AgentRuntime>,
        call_id: &ToolCallId,
        signal: AbortSignal,
    ) -> Result<Pin<Box<dyn Stream<Item = WaitFrame> + Send>>, UserQuestionServiceError> {
        self.assert_live_root(&agent)?;
        let wait = self
            .inner
            .waits
            .lock()
            .ok()
            .and_then(|waits| waits.get(&agent.id())?.get(call_id).cloned());
        Ok(match wait {
            Some(wait) => Box::pin(wait.attach(signal)),
            None => Box::pin(stream::empty()),
        })
    }

    fn answerers_for(
        &self,
        agent: Option<&Arc<dyn AgentRuntime>>,
    ) -> Vec<Arc<dyn UserQuestionAnswerer>> {
        let agent_id = agent.map(|agent| agent.id());
        self.inner
            .answerers
            .read()
            .map(|answerers| {
                answerers
                    .iter()
                    .filter(|registered| match (&registered.scope, &agent_id) {
                        (None, _) => true,
                        (Some(scope), Some(agent)) => scope == agent,
                        (Some(_), None) => false,
                    })
                    .map(|registered| registered.answerer.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn validate_ask(&self, request: &AskUserQuestionRequest) -> Result<(), UserQuestionError> {
        if request.signal.as_ref().is_some_and(AbortSignal::aborted) {
            return Err(aborted_question(None));
        }
        if request.questions.is_empty() {
            return Err(UserQuestionError::new(
                "ask_user_question requires at least one question",
                "EMPTY_QUESTIONS",
            ));
        }
        if let Some(agent) = &request.agent {
            self.assert_live_root(agent)?;
        }
        for question in &request.questions {
            let Some(intent) = &question.intent else {
                continue;
            };
            let labels = intent.action_labels();
            let options = question.options.as_deref().unwrap_or(&[]);
            let unoffered = labels
                .iter()
                .copied()
                .find(|label| !options.iter().any(|option| option.label == *label));
            if let Some(unoffered) = unoffered {
                if matches!(intent, AskUserQuestionIntent::PlanReview { .. }) {
                    let approve = match intent {
                        AskUserQuestionIntent::PlanReview { approve, .. } => approve,
                        AskUserQuestionIntent::Approval { .. } => unreachable!(),
                    };
                    return Err(UserQuestionError::new(
                        format!(
                            "question {} declares intent {} whose approve label {} names none of its options",
                            question.id,
                            intent.kind_name(),
                            serde_json::to_string(approve).unwrap_or_else(|_| "\"\"".to_owned())
                        ),
                        "BAD_INTENT",
                    ));
                }
                return Err(UserQuestionError::new(
                    format!(
                        "question {} declares intent {} whose action label {} names none of its options",
                        question.id,
                        intent.kind_name(),
                        serde_json::to_string(unoffered).unwrap_or_else(|_| "\"\"".to_owned())
                    ),
                    "BAD_INTENT",
                ));
            }
            if question.detail.is_none() {
                let detail = if matches!(intent, AskUserQuestionIntent::Approval { .. }) {
                    "scope detail it requires"
                } else {
                    "detail it reviews"
                };
                return Err(UserQuestionError::new(
                    format!(
                        "question {} declares intent {} without the {}",
                        question.id,
                        intent.kind_name(),
                        detail
                    ),
                    "BAD_INTENT",
                ));
            }
            if let AskUserQuestionIntent::Approval { .. } = intent {
                if request.questions.len() != 1 {
                    return Err(UserQuestionError::new(
                        format!(
                            "approval presentation requires one question; received {}",
                            request.questions.len()
                        ),
                        "BAD_INTENT",
                    ));
                }
                if question.multi_select == Some(true) {
                    return Err(UserQuestionError::new(
                        format!(
                            "approval question {} does not support multiSelect",
                            question.id
                        ),
                        "BAD_INTENT",
                    ));
                }
                if request.wait.is_some() {
                    return Err(UserQuestionError::new(
                        format!(
                            "approval question {} requires a blocking request without wait",
                            question.id
                        ),
                        "BAD_INTENT",
                    ));
                }
                if labels.iter().collect::<HashSet<_>>().len() != labels.len() {
                    return Err(UserQuestionError::new(
                        format!(
                            "approval question {} requires distinct action labels; received {}",
                            question.id,
                            serde_json::to_string(&labels).unwrap_or_else(|_| "[]".to_owned())
                        ),
                        "BAD_INTENT",
                    ));
                }
                if options.len() != labels.len() {
                    return Err(UserQuestionError::new(
                        format!(
                            "approval question {} requires {} options matching its actions; received {}",
                            question.id,
                            labels.len(),
                            options.len()
                        ),
                        "BAD_INTENT",
                    ));
                }
            }
        }
        Ok(())
    }

    fn classify_provider_failure(
        failure: ProviderFailure,
        signal: Option<&AbortSignal>,
    ) -> UserQuestionServiceError {
        let facts = failure.facts();
        match failure {
            ProviderFailure::UserQuestion(error) => error.into(),
            ProviderFailure::TransportedUserQuestion {
                message,
                code,
                original,
            } => UserQuestionError::with_cause(message, code, original).into(),
            failure => {
                if signal.is_some_and(AbortSignal::aborted) {
                    return aborted_question(Some(facts)).into();
                }
                if let ProviderFailure::Harness(error) = failure {
                    return error.into();
                }
                let message = match &failure {
                    ProviderFailure::Error(error) => error.message.clone(),
                    _ => "the user-questions answerer failed before the user answered".to_owned(),
                };
                UserQuestionError::with_cause(message, "PROVIDER_ERROR", facts).into()
            }
        }
    }

    /// Ask the composed answerer waterfall and wait for the user's answer.
    pub async fn ask(
        &self,
        request: AskUserQuestionRequest,
    ) -> Result<AskUserQuestionAnswer, UserQuestionServiceError> {
        self.validate_ask(&request)?;
        let answerers = self.answerers_for(request.agent.as_ref());
        let signal = request.signal.clone();
        let result = dispatch_answerer(answerers, 0, request).await;
        result.map_err(|failure| Self::classify_provider_failure(failure, signal.as_ref()))
    }

    /// Foreground wait whose first settlement the Client decides. `ASK_TIMED_OUT`
    /// maps to the pending result; every other failure follows `ask()` classification.
    pub async fn ask_timed(
        &self,
        mut request: AskUserQuestionRequest,
        call_id: ToolCallId,
        timeout_ms: f64,
    ) -> Result<TimedUserQuestionResult, UserQuestionServiceError> {
        if !timeout_ms.is_finite()
            || timeout_ms.fract() != 0.0
            || timeout_ms < 1.0
            || timeout_ms > MAX_PLATFORM_TIMER_MS
        {
            return Err(UserQuestionError::new(
                "timeout must fit a positive platform timer",
                "BAD_TIMEOUT",
            )
            .into());
        }
        let Some(agent) = request.agent.clone() else {
            return Err(UserQuestionError::new(
                "human interaction requires the exact live calling agent when an agent is supplied",
                "CALLER_NOT_LIVE",
            )
            .into());
        };
        self.assert_live_root(&agent)?;

        let timeout_error = UserQuestionError::new(
            "ask_user_question timed out before the user answered",
            "ASK_TIMED_OUT",
        );
        let deadline = now_epoch_ms().saturating_add(timeout_ms as i64);
        let wait = TimedQuestionWait::new(deadline, request.signal.clone(), timeout_error.facts());
        {
            let Ok(mut waits) = self.inner.waits.lock() else {
                return Err(UserQuestionError::new(
                    "foreground wait registry is unavailable",
                    "WAIT_REGISTRY",
                )
                .into());
            };
            let calls = waits.entry(agent.id()).or_default();
            if calls.contains_key(&call_id) {
                return Err(UserQuestionError::new(
                    "the question call already has a foreground wait",
                    "DUPLICATE_WAIT",
                )
                .into());
            }
            calls.insert(call_id.clone(), wait.clone());
        }

        enum TimedRejection {
            Service(UserQuestionServiceError),
            Abort(Option<ErrorFacts>),
        }

        request.signal = Some(wait.signal());
        request.wait = Some(AskUserQuestionWait {
            call_id: call_id.clone(),
            timed: Some(true),
        });
        let first = match self.ask(request).await {
            Ok(answer) => Ok(TimedUserQuestionResult::Answer(answer)),
            Err(error) => {
                if wait.signal().aborted() {
                    Err(TimedRejection::Abort(wait.signal().reason()))
                } else if error.code() == Some("NO_PROVIDER") {
                    wait.done().await;
                    Err(TimedRejection::Abort(wait.signal().reason()))
                } else {
                    Err(TimedRejection::Service(error))
                }
            }
        };

        let result = match first {
            Ok(answer) => Ok(answer),
            Err(TimedRejection::Service(error))
                if matches!(
                    &error,
                    UserQuestionServiceError::UserQuestion(question) if question.code == "ASK_TIMED_OUT"
                ) =>
            {
                Ok(TimedUserQuestionResult::Pending {
                    call_id: call_id.clone(),
                })
            }
            Err(TimedRejection::Service(error)) if wait.signal().aborted() => {
                Err(aborted_question(Some(error.facts())).into())
            }
            Err(TimedRejection::Service(error)) => Err(error),
            Err(TimedRejection::Abort(Some(facts)))
                if facts.name.as_deref() == Some("UserQuestionError")
                    && facts.code.as_deref() == Some("ASK_TIMED_OUT") =>
            {
                Ok(TimedUserQuestionResult::Pending {
                    call_id: call_id.clone(),
                })
            }
            Err(TimedRejection::Abort(reason)) => Err(aborted_question(reason).into()),
        };

        wait.close(Some(aborted_question(None).facts()));
        if let Ok(mut waits) = self.inner.waits.lock()
            && let Some(calls) = waits.get_mut(&agent.id())
        {
            calls.remove(&call_id);
            if calls.is_empty() {
                waits.remove(&agent.id());
            }
        }
        result
    }
}

fn dispatch_answerer(
    answerers: Vec<Arc<dyn UserQuestionAnswerer>>,
    index: usize,
    request: AskUserQuestionRequest,
) -> AnswerFuture {
    let Some(answerer) = answerers.get(index).cloned() else {
        return Box::pin(async {
            Err(ProviderFailure::UserQuestion(UserQuestionError::new(
                "no user-questions answerer accepted the request",
                "NO_PROVIDER",
            )))
        });
    };
    let next = Box::new(move |request: AskUserQuestionRequest| {
        dispatch_answerer(answerers, index + 1, request)
    });
    answerer.ask(request, next)
}

fn now_epoch_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u006c::facades::DirectAnswerer;
    use crate::units::u006c::types::{
        AskUserQuestionAnswerItem, AskUserQuestionIntent, AskUserQuestionOption,
    };
    use dsh_core::ids::{SessionLogOffset, SessionSeq};
    use serde_json::json;
    use std::sync::Mutex as StdMutex;
    use std::sync::atomic::AtomicUsize;

    struct TestAgent {
        id: AgentId,
        session: SessionId,
        subagent: bool,
        inbox: StdMutex<Vec<UserMessage>>,
        steered: StdMutex<Vec<UserMessage>>,
    }

    impl TestAgent {
        fn new(id: &str) -> Self {
            Self {
                id: AgentId::from(id),
                session: SessionId::from(format!("session-{id}")),
                subagent: false,
                inbox: StdMutex::new(Vec::new()),
                steered: StdMutex::new(Vec::new()),
            }
        }
    }

    impl AgentRuntime for TestAgent {
        fn id(&self) -> AgentId {
            self.id.clone()
        }

        fn session_id(&self) -> SessionId {
            self.session.clone()
        }

        fn is_subagent_origin(&self) -> bool {
            self.subagent
        }

        fn inbox_contains_user_question_reply(&self, call_id: &ToolCallId) -> bool {
            self.inbox
                .lock()
                .map(|messages| {
                    messages
                        .iter()
                        .any(|message| message.source.is_user_question_reply(call_id))
                })
                .unwrap_or(false)
        }

        fn steer(&self, message: UserMessage) -> Result<(), ErrorFacts> {
            self.steered
                .lock()
                .map_err(|_| ErrorFacts::message("steered lock poisoned"))?
                .push(message.clone());
            self.inbox
                .lock()
                .map_err(|_| ErrorFacts::message("inbox lock poisoned"))?
                .push(message);
            Ok(())
        }
    }

    fn event(seq: u64, kind: &str, data: Value) -> EventEnvelope {
        EventEnvelope {
            kind: kind.to_owned(),
            seq: SessionSeq::try_from(seq).unwrap(),
            time: seq as i64,
            data,
            ignorable: None,
            surface_op: None,
            source_event_seqs: None,
        }
    }

    const ARGUMENTS: &str = "{\"questions\":[{\"id\":\"scope\",\"question\":\"Which scope?\",\"options\":[{\"label\":\"Tool only\"}]}]}";

    fn continued_events() -> Vec<EventEnvelope> {
        vec![
            event(
                0,
                "request/header",
                json!({"header":{"config":{},"tools":[{"name":"ask_user_question","parameters":{"type":"object","properties":{"questions":{"type":"array"},"timeout":{"type":"integer"}}}}]},"reason":"initial"}),
            ),
            event(
                1,
                "tool/call",
                json!({"turn":1,"step":1,"callId":"call_ask_1","name":"ask_user_question","arguments":ARGUMENTS}),
            ),
            event(
                2,
                "tool/result",
                json!({"turn":1,"step":1,"message":{"role":"tool","id":"tool-message","source":{"kind":"tool","callId":"call_ask_1"},"toolCallId":"call_ask_1","content":[{"type":"text","text":"{\"pending\":true,\"callId\":\"call_ask_1\"}"}],"isError":false}}),
            ),
        ]
    }

    fn live_context(
        id: &str,
    ) -> (
        UserQuestionService,
        Arc<LiveAgentRegistry>,
        Arc<UserQuestionProjectionStore>,
        Arc<TestAgent>,
    ) {
        let registry = Arc::new(LiveAgentRegistry::new());
        let projections = Arc::new(UserQuestionProjectionStore::new());
        let service = UserQuestionService::new(Some(registry.clone()), Some(projections.clone()));
        let agent = Arc::new(TestAgent::new(id));
        registry.enter(agent.clone());
        projections.ensure_session(agent.session.clone(), SessionLogOffset::ZERO);
        (service, registry, projections, agent)
    }

    fn continued_context(
        id: &str,
    ) -> (
        UserQuestionService,
        Arc<UserQuestionProjectionStore>,
        Arc<TestAgent>,
    ) {
        let (service, _, projections, agent) = live_context(id);
        for event in continued_events() {
            projections.apply_event(&agent.session, &event);
        }
        (service, projections, agent)
    }

    fn batch() -> AskUserQuestionAnswer {
        AskUserQuestionAnswer {
            answers: vec![AskUserQuestionAnswerItem {
                id: "scope".to_owned(),
                selected: vec!["Tool only".to_owned()],
                custom: None,
            }],
        }
    }

    #[tokio::test]
    async fn ask_delegates_and_disposal_restores_no_provider() {
        let service = UserQuestionService::default();
        let calls = Arc::new(AtomicUsize::new(0));
        let answerer = Arc::new(DirectAnswerer {
            ask: {
                let calls = calls.clone();
                move |request: AskUserQuestionRequest| -> AnswerFuture {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Box::pin(async move {
                        Ok(AskUserQuestionAnswer {
                            answers: request
                                .questions
                                .iter()
                                .map(|question| AskUserQuestionAnswerItem {
                                    id: question.id.clone(),
                                    selected: vec!["yes".to_owned()],
                                    custom: None,
                                })
                                .collect(),
                        })
                    })
                }
            },
        });
        let registration = service.register_answerer(answerer);
        let question = AskUserQuestionItem {
            id: "confirm".to_owned(),
            question: "Proceed?".to_owned(),
            detail: None,
            header: None,
            options: Some(vec![AskUserQuestionOption {
                label: "yes".to_owned(),
                description: None,
            }]),
            multi_select: None,
            intent: None,
        };
        let answer = service
            .ask(AskUserQuestionRequest::new(vec![question]))
            .await
            .unwrap();
        assert_eq!(answer.answers[0].selected, ["yes"]);
        drop(registration);
        let error = service
            .ask(AskUserQuestionRequest::new(vec![AskUserQuestionItem {
                id: "confirm".to_owned(),
                question: "Proceed?".to_owned(),
                detail: None,
                header: None,
                options: None,
                multi_select: None,
                intent: None,
            }]))
            .await
            .unwrap_err();
        assert_eq!(error.code(), Some("NO_PROVIDER"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn fixed_intent_validation_is_exact_and_precedes_provider() {
        let service = UserQuestionService::default();
        let mut question = AskUserQuestionItem {
            id: "access".to_owned(),
            question: "Allow access?".to_owned(),
            detail: Some("Scope of access".to_owned()),
            header: None,
            options: Some(vec![
                AskUserQuestionOption {
                    label: "Task".to_owned(),
                    description: None,
                },
                AskUserQuestionOption {
                    label: "Deny".to_owned(),
                    description: None,
                },
                AskUserQuestionOption {
                    label: "Always".to_owned(),
                    description: None,
                },
            ]),
            multi_select: None,
            intent: Some(AskUserQuestionIntent::Approval {
                approve: "Task".to_owned(),
                reject: "Deny".to_owned(),
                always: Some("Always".to_owned()),
                subject: None,
                display: None,
            }),
        };
        service
            .ask(AskUserQuestionRequest::new(vec![question.clone()]))
            .await
            .unwrap_err();
        question.intent = Some(AskUserQuestionIntent::Approval {
            approve: "Unknown".to_owned(),
            reject: "Deny".to_owned(),
            always: Some("Always".to_owned()),
            subject: None,
            display: None,
        });
        let error = service
            .ask(AskUserQuestionRequest::new(vec![question]))
            .await
            .unwrap_err();
        assert_eq!(error.code(), Some("BAD_INTENT"));
        assert_eq!(
            error.message(),
            "question access declares intent approval whose action label \"Unknown\" names none of its options"
        );
    }

    #[tokio::test]
    async fn continued_answer_steers_exact_payload_and_closes_on_admission() {
        let (service, projections, agent) = continued_context("late-answer");
        let call_id = ToolCallId::from("call_ask_1");
        assert!(
            service
                .answer(agent.clone(), call_id.clone(), batch())
                .unwrap()
        );
        let steered = agent.steered.lock().unwrap()[0].clone();
        assert!(steered.source.is_user_question_reply(&call_id));
        let text = steered.content[0].text().unwrap();
        let payload: Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["kind"], json!("answer_to_pending_question"));
        assert_eq!(payload["tool"], json!("ask_user_question"));
        assert_eq!(payload["callId"], json!("call_ask_1"));
        assert_eq!(
            payload["answers"],
            serde_json::to_value(batch().answers).unwrap()
        );
        assert_eq!(payload["questions"][0]["multiSelect"], Value::Null);

        let duplicate = service
            .answer(agent.clone(), call_id.clone(), batch())
            .unwrap_err();
        assert_eq!(duplicate.code(), Some("REPLY_QUEUED"));

        let message_value = serde_json::to_value(&steered).unwrap();
        let admitted = event(3, "user/message", message_value);
        projections.apply_event(&agent.session, &admitted);
        service.note_session_event(agent.session.clone(), &admitted);
        assert!(!service.answer(agent.clone(), call_id, batch()).unwrap());
    }

    #[tokio::test]
    async fn discarded_queued_reply_permits_retry() {
        let (service, _, agent) = continued_context("late-discard");
        let call_id = ToolCallId::from("call_ask_1");
        assert!(
            service
                .answer(agent.clone(), call_id.clone(), batch())
                .unwrap()
        );
        let first = agent.steered.lock().unwrap()[0].clone();
        agent.inbox.lock().unwrap().clear();
        service.note_inbox_discarded(agent.session.clone(), &first);
        assert!(service.answer(agent.clone(), call_id, batch()).unwrap());
        assert_eq!(agent.steered.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn malformed_late_answer_names_each_question_exactly_once() {
        let (service, _, agent) = continued_context("late-malformed");
        let error = service
            .answer(
                agent.clone(),
                ToolCallId::from("call_ask_1"),
                AskUserQuestionAnswer { answers: vec![] },
            )
            .unwrap_err();
        assert_eq!(error.code(), Some("BAD_ANSWER"));
        assert_eq!(
            error.message(),
            "the answer batch for call_ask_1 must name each of its 1 questions exactly once"
        );
    }

    #[tokio::test]
    async fn timed_provider_deadline_maps_to_pending() {
        let (_, registry, _, agent) = live_context("timed-client-deadline");
        let service = UserQuestionService::new(Some(registry.clone()), None);
        let answerer = Arc::new(DirectAnswerer {
            ask: |_request| -> AnswerFuture {
                Box::pin(async {
                    Err(ProviderFailure::UserQuestion(UserQuestionError::new(
                        "client rejected with ASK_TIMED_OUT",
                        "ASK_TIMED_OUT",
                    )))
                })
            },
        });
        let _registration = service.register_answerer(answerer);
        let mut request = AskUserQuestionRequest::new(vec![AskUserQuestionItem {
            id: "scope".to_owned(),
            question: "Which scope?".to_owned(),
            detail: None,
            header: None,
            options: None,
            multi_select: None,
            intent: None,
        }]);
        request.agent = Some(agent);
        let result = service
            .ask_timed(request, ToolCallId::from("ask-timed"), 120_000.0)
            .await
            .unwrap();
        assert_eq!(
            result,
            TimedUserQuestionResult::Pending {
                call_id: ToolCallId::from("ask-timed")
            }
        );
    }

    #[tokio::test]
    async fn unclaimed_no_provider_wait_expires_to_pending() {
        let (_, registry, _, agent) = live_context("timed-no-provider");
        let service = UserQuestionService::new(Some(registry.clone()), None);
        let mut request = AskUserQuestionRequest::new(vec![AskUserQuestionItem {
            id: "scope".to_owned(),
            question: "Which scope?".to_owned(),
            detail: None,
            header: None,
            options: None,
            multi_select: None,
            intent: None,
        }]);
        request.agent = Some(agent);
        let result = service
            .ask_timed(request, ToolCallId::from("ask-timed"), 20.0)
            .await
            .unwrap();
        assert!(matches!(result, TimedUserQuestionResult::Pending { .. }));
    }
}
