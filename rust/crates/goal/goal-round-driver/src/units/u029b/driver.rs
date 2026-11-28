//! Same-session goal-round driver and race fences.
//!
//! The TypeScript implementation is a Cordis function plugin. The Rust tree's
//! shared Cordis event surface is still being integrated, so this unit exposes
//! the exact listener operations as methods on [`GoalRoundDriver`]. Integration
//! binds one Cordis event or inbox hook to each method without translating semantics.

use std::collections::HashMap;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::content::{ContentBlock, MessageId};
use dsh_prelude::anyhow::{self, Result};
use dsh_prelude::async_trait;
use dsh_prelude::futures::{FutureExt, future::join_all};
use dsh_prelude::tokio;
use dsh_prelude::tokio::sync::watch;
use dsh_prelude::tokio::task::JoinHandle;

use super::model::{
    GoalActivation, GoalBlockReason, GoalMessageSource, GoalPhase, GoalRef, GoalView,
    MessageSource, RoundIdentity, SessionId, UserMessage, create_user_message, goal_ref,
    is_goal_round_source, render_thrown, same_round,
};
use super::prompt::render_goal_round_prompt;

pub const NAME: &str = "goal-round-driver";
pub const INJECT: [&str; 3] = ["agents", "goals", "sessions"];

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentRuntimeStatus {
    Idle,
    Running,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelCause {
    User,
    Parent,
    Disposed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CancelOptions {
    pub keep_inbox: bool,
}

/// Session handle used only as the exact durability-checkpoint target.
pub trait SessionHandle: Send + Sync {
    fn id(&self) -> SessionId;
}

/// Public operations of one exact live agent needed by the driver.
pub trait AgentHandle: Send + Sync {
    fn id(&self) -> SessionId;
    /// Process-local identity of this exact lifecycle object. TypeScript uses
    /// object identity; Rust integrations normally return a pointer or serial.
    fn lifecycle_key(&self) -> u64;
    fn session(&self) -> Arc<dyn SessionHandle>;
    fn status(&self) -> AgentRuntimeStatus;
    fn followup(&self, message: UserMessage) -> Result<()>;
    fn cancel(&self, cause: CancelCause, options: CancelOptions) -> Result<()>;
    fn when_idle(&self) -> BoxFuture<()>;
    fn inbox_remove(&self, message_id: &str) -> Result<bool>;
    fn inbox_next_step_contains(&self, message_id: &str) -> bool;
    fn inbox_next_turn_contains(&self, message_id: &str) -> bool;
    fn inbox_prepend_next_step(&self, message: UserMessage) -> Result<()>;
}

/// Agent directory and initiator facts owned by the agent service.
pub trait AgentDirectory: Send + Sync {
    /// Whether this exact handle is still the live agent for its id. This is
    /// an object-identity check in TypeScript, not merely an id lookup.
    fn is_current(&self, agent: &Arc<dyn AgentHandle>) -> bool;
    /// Whether the currently executing initiator is this exact agent.
    fn current_initiator_is(&self, agent: &Arc<dyn AgentHandle>) -> bool;
    /// Exact currently live agents, used when the plugin is hot-loaded.
    fn list(&self) -> Vec<Arc<dyn AgentHandle>>;
}

/// Durable goal operations used by the driver. Mutations have already committed
/// when successful, matching `ctx.goals`.
pub trait GoalService: Send + Sync {
    fn get(&self, agent: &Arc<dyn AgentHandle>) -> Result<Option<GoalView>>;
    fn disarm(&self, agent: &Arc<dyn AgentHandle>) -> Result<()>;
    fn pause(&self, agent: &Arc<dyn AgentHandle>, goal: &GoalRef) -> Result<()>;
    fn block(
        &self,
        agent: &Arc<dyn AgentHandle>,
        goal: &GoalRef,
        reason: GoalBlockReason,
    ) -> Result<()>;
}

/// Session durability barrier.
#[async_trait]
pub trait SessionService: Send + Sync {
    async fn flush(&self, session: Arc<dyn SessionHandle>) -> Result<()>;
}

/// Optional descendant-work barrier supplied by the subagent service.
#[async_trait]
pub trait SubagentService: Send + Sync {
    async fn wait_for_tree_work(&self, agent: Arc<dyn AgentHandle>) -> Result<()>;
}

pub trait DriverLogger: Send + Sync {
    fn warn(&self, message: &str);
}

/// The initiator-isolated scheduler seam. `withoutInitiator` in TypeScript is
/// both a spawn boundary and an attribution fence; embedding this trait keeps
/// that attribution semantic explicit in Rust integrations.
pub trait InitiatorIsolator: Send + Sync {
    fn spawn_without_initiator(&self, task: BoxFuture<()>) -> Result<JoinHandle<()>>;
}

pub struct TokioInitiatorIsolator;

impl InitiatorIsolator for TokioInitiatorIsolator {
    fn spawn_without_initiator(&self, task: BoxFuture<()>) -> Result<JoinHandle<()>> {
        let handle = dsh_prelude::tokio::runtime::Handle::try_current().map_err(|error| {
            anyhow::anyhow!("no active Tokio runtime for goal-round driver: {error}")
        })?;
        Ok(handle.spawn(task))
    }
}

#[derive(Clone)]
pub struct DriverServices {
    pub agents: Arc<dyn AgentDirectory>,
    pub goals: Arc<dyn GoalService>,
    pub sessions: Arc<dyn SessionService>,
    pub subagents: Option<Arc<dyn SubagentService>>,
    pub logger: Arc<dyn DriverLogger>,
    pub isolator: Arc<dyn InitiatorIsolator>,
}

impl DriverServices {
    pub fn new(
        agents: Arc<dyn AgentDirectory>,
        goals: Arc<dyn GoalService>,
        sessions: Arc<dyn SessionService>,
        subagents: Option<Arc<dyn SubagentService>>,
        logger: Arc<dyn DriverLogger>,
    ) -> Self {
        Self {
            agents,
            goals,
            sessions,
            subagents,
            logger,
            isolator: Arc::new(TokioInitiatorIsolator),
        }
    }

    pub fn with_isolator(mut self, isolator: Arc<dyn InitiatorIsolator>) -> Self {
        self.isolator = isolator;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoundPhase {
    Queued,
    Claimed,
    Admitted,
}

/// One queued, claimed, or admitted goal message retained until whole-agent quiescence.
#[derive(Debug, Clone)]
pub struct RoundAttempt {
    pub goal_id: super::model::GoalId,
    pub revision: u64,
    pub round: u64,
    pub message_id: MessageId,
    pub content: Vec<ContentBlock>,
    pub phase: RoundPhase,
    pub cancelled: bool,
    pub stale: bool,
}

/// Serialized process-local scheduling state for one exact Agent lifecycle.
impl RoundAttempt {
    pub fn identity(&self) -> RoundIdentity {
        RoundIdentity {
            goal_id: self.goal_id.clone(),
            revision: self.revision,
            round: self.round,
        }
    }
}

pub struct DriverState {
    pub agent: Arc<dyn AgentHandle>,
    pub attempt: Option<RoundAttempt>,
    pub competing_queued: bool,
    pub needs_checkpoint: bool,
    pub requested: bool,
    scheduling: bool,
    pub run: Option<JoinHandle<()>>,
    pub stopping: bool,
}

impl DriverState {
    fn new(agent: Arc<dyn AgentHandle>) -> Self {
        Self {
            agent,
            attempt: None,
            competing_queued: false,
            needs_checkpoint: false,
            requested: false,
            scheduling: false,
            run: None,
            stopping: false,
        }
    }
}

type SharedState = Arc<Mutex<DriverState>>;

fn lock_state(state: &SharedState) -> std::sync::MutexGuard<'_, DriverState> {
    state.lock().expect("goal-round-driver state poisoned")
}

fn state_key(agent: &Arc<dyn AgentHandle>) -> String {
    format!("{}:{}", agent.id(), agent.lifecycle_key())
}

/// Compare the complete queued record to the driver's reservation. Rust's
/// typed content equality is the structural equality boundary used at the
/// inbox/session boundary; unknown blocks remain represented in the canonical
/// LLM vocabulary.
pub fn same_queued(
    content: &[ContentBlock],
    source: &MessageSource,
    attempt: &RoundAttempt,
) -> bool {
    source
        .as_goal()
        .is_some_and(|goal| goal.round > 0 && same_round(goal, &attempt.identity()))
        && content == attempt.content
}

pub fn drivable(goal: Option<&GoalView>) -> bool {
    matches!(goal, Some(goal) if goal.phase == GoalPhase::Active && goal.activation == GoalActivation::Armed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoalOperation {
    Create,
    Edit,
    Pause,
    Resume,
    Complete,
    Block,
    Clear,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalChanged {
    pub operation: GoalOperation,
    pub goal_ref: GoalRef,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbortReason {
    User,
    Parent,
    Disposed,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnEndReason {
    MaxTokens,
    Aborted(AbortReason),
    Completed,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriverSessionEvent {
    UserMessage { message_id: MessageId },
    TurnEnd { reason: TurnEndReason },
    Other,
}

/// Aborted-step signal observed by the pre-step fence.
#[derive(Clone, Default)]
pub struct PreStepSignal {
    aborted: Arc<AtomicBool>,
}

impl PreStepSignal {
    pub fn aborted(&self) -> bool {
        self.aborted.load(Ordering::SeqCst)
    }

    pub fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PreStepDecision {
    Reject,
    Enter {
        messages: Vec<UserMessage>,
        starts_request_series: bool,
    },
}

impl PreStepDecision {
    pub fn enter(messages: Vec<UserMessage>) -> Self {
        Self::Enter {
            messages,
            starts_request_series: false,
        }
    }
}

struct DriverInner {
    services: DriverServices,
    states: Mutex<HashMap<SessionId, SharedState>>,
    fiber_active: AtomicBool,
    unloading: watch::Sender<bool>,
}

/// Automatic same-session continuation owner.
#[derive(Clone)]
pub struct GoalRoundDriver {
    inner: Arc<DriverInner>,
}

impl GoalRoundDriver {
    pub fn new(services: DriverServices) -> Self {
        Self {
            inner: Arc::new(DriverInner {
                services,
                states: Mutex::new(HashMap::new()),
                fiber_active: AtomicBool::new(true),
                unloading: watch::channel(false).0,
            }),
        }
    }

    fn warn(&self, message: String) {
        self.inner.services.logger.warn(&message);
    }

    fn state_for(&self, agent: Arc<dyn AgentHandle>) -> SharedState {
        let mut states = self
            .inner
            .states
            .lock()
            .expect("goal-round-driver states poisoned");
        states
            .entry(state_key(&agent))
            .or_insert_with(|| Arc::new(Mutex::new(DriverState::new(agent))))
            .clone()
    }

    fn current_goal(&self, agent: &Arc<dyn AgentHandle>) -> Result<Option<GoalView>> {
        if !self.inner.services.agents.is_current(agent) {
            return Ok(None);
        }
        self.inner.services.goals.get(agent)
    }

    fn ready_to_drive(&self, state: &SharedState) -> bool {
        let state = lock_state(state);
        self.inner.fiber_active.load(Ordering::SeqCst)
            && !state.stopping
            && self.inner.services.agents.is_current(&state.agent)
            && state.agent.status() == AgentRuntimeStatus::Idle
            && !state.competing_queued
    }

    fn ready_after_checkpoint(&self, state: &SharedState) -> bool {
        self.ready_to_drive(state) && !lock_state(state).needs_checkpoint
    }

    /// Remove automatic authority while preserving the durable phase. Disarm
    /// failures are contained and logged exactly at this local boundary.
    pub fn disarm(&self, state: &SharedState) {
        let agent = lock_state(state).agent.clone();
        let result = self.current_goal(&agent).and_then(|goal| {
            if matches!(goal, Some(goal) if goal.activation == GoalActivation::Armed) {
                self.inner.services.goals.disarm(&agent)
            } else {
                Ok(())
            }
        });
        if let Err(error) = result {
            self.warn(format!(
                "goal-round-driver: could not disarm agent \"{}\": {}",
                agent.id(),
                render_thrown(&error)
            ));
        }
    }

    fn restore_other_claimed(
        agent: &Arc<dyn AgentHandle>,
        messages: &[UserMessage],
        message_id: &str,
    ) -> Result<()> {
        let retained: Vec<&UserMessage> = messages
            .iter()
            .filter(|message| message.id != message_id && !message.source.goal_round_zero())
            .collect();
        for message in retained.into_iter().rev() {
            if agent.inbox_next_step_contains(&message.id)
                || agent.inbox_next_turn_contains(&message.id)
            {
                continue;
            }
            agent.inbox_prepend_next_step(message.clone())?;
        }
        Ok(())
    }

    /// Process admitted work at quiescence, then reserve at most one next round.
    pub async fn drive_once(&self, state: SharedState) -> Result<()> {
        let agent = lock_state(&state).agent.clone();
        if !self.ready_to_drive(&state) {
            return Ok(());
        }

        let needs_checkpoint = {
            let mut locked = lock_state(&state);
            if locked.needs_checkpoint {
                locked.needs_checkpoint = false;
                true
            } else {
                false
            }
        };
        if needs_checkpoint {
            if let Err(error) = self.inner.services.sessions.flush(agent.session()).await {
                self.warn(format!(
                    "goal-round-driver: durability checkpoint failed for agent \"{}\": {}",
                    agent.id(),
                    render_thrown(&error)
                ));
                self.disarm(&state);
                return Ok(());
            }
            if !self.ready_after_checkpoint(&state) {
                return Ok(());
            }
        }

        let had_attempt = {
            let mut locked = lock_state(&state);
            if locked.attempt.take().is_some() {
                locked.needs_checkpoint = true;
                locked.requested = true;
                true
            } else {
                false
            }
        };
        if had_attempt {
            return Ok(());
        }

        let Some(goal) = self.current_goal(&agent)? else {
            return Ok(());
        };
        if !drivable(Some(&goal)) {
            return Ok(());
        }

        if let Some(subagents) = &self.inner.services.subagents {
            let mut unloading = self.inner.unloading.subscribe();
            if *unloading.borrow() {
                return Ok(());
            }
            let wait = subagents.wait_for_tree_work(agent.clone());
            tokio::pin!(wait);
            tokio::select! {
                result = &mut wait => result?,
                changed = unloading.changed() => {
                    if changed.is_ok() && *unloading.borrow() {
                        return Ok(());
                    }
                }
            }
            if !self.ready_after_checkpoint(&state) {
                return Ok(());
            }
        }

        if goal.rounds_started >= goal.max_goal_rounds {
            self.inner.services.goals.block(
                &agent,
                &goal_ref(&goal),
                GoalBlockReason {
                    code: "round-limit".to_owned(),
                    message: format!(
                        "Goal reached its configured limit of {} rounds.",
                        goal.max_goal_rounds
                    ),
                },
            )?;
            return Ok(());
        }

        let round = goal.rounds_started + 1;
        let content = render_goal_round_prompt(&goal, round);
        let source = GoalMessageSource {
            goal_id: goal.id.clone(),
            revision: goal.revision,
            round,
        };
        let message = create_user_message(content.clone(), MessageSource::Goal(source.clone()));
        let reservation = RoundAttempt {
            goal_id: source.goal_id,
            revision: source.revision,
            round,
            message_id: message.id.clone(),
            content,
            phase: RoundPhase::Queued,
            cancelled: false,
            stale: false,
        };
        lock_state(&state).attempt = Some(reservation);
        if let Err(error) = agent.followup(message) {
            lock_state(&state).attempt = None;
            self.warn(format!(
                "goal-round-driver: could not queue round {round} for agent \"{}\": {}",
                agent.id(),
                render_thrown(&error)
            ));
            if let Some(latest) = self.current_goal(&agent)?
                && latest.id == goal.id
                && latest.revision == goal.revision
                && latest.phase == GoalPhase::Active
                && latest.activation == GoalActivation::Armed
            {
                self.inner.services.goals.block(
                    &agent,
                    &goal_ref(&latest),
                    GoalBlockReason {
                        code: "queue-failed".to_owned(),
                        message: format!(
                            "Could not queue goal round {round}: {}",
                            render_thrown(&error)
                        ),
                    },
                )?;
            }
        }
        Ok(())
    }

    /// Coalesce triggers onto one agent-local serialized driver.
    pub fn request_drive(&self, state: &SharedState) {
        {
            let mut locked = lock_state(state);
            if locked.stopping {
                return;
            }
            locked.requested = true;
            if locked.run.is_some() || locked.scheduling {
                return;
            }
            locked.scheduling = true;
        }

        let driver = self.clone();
        let shared = state.clone();
        let runner = {
            let driver = driver.clone();
            let shared = shared.clone();
            async move {
                loop {
                    let again = {
                        let locked = lock_state(&shared);
                        locked.requested && !locked.stopping
                    };
                    if !again {
                        break;
                    }
                    lock_state(&shared).requested = false;
                    if let Err(error) = driver.drive_once(shared.clone()).await {
                        let agent_id = lock_state(&shared).agent.id();
                        driver.warn(format!(
                            "goal-round-driver: driver failed for agent \"{agent_id}\": {}",
                            render_thrown(&error)
                        ));
                        driver.disarm(&shared);
                    }
                }
            }
        };
        let task: BoxFuture<()> = Box::pin(async move {
            if AssertUnwindSafe(runner).catch_unwind().await.is_err() {
                let agent_id = lock_state(&shared).agent.id();
                driver.warn(format!(
                    "goal-round-driver: driver task rejected for agent \"{agent_id}\": driver task panicked"
                ));
                driver.disarm(&shared);
            }
            lock_state(&shared).run = None;
            let restart = {
                let locked = lock_state(&shared);
                locked.requested && !locked.stopping
            };
            if restart {
                driver.request_drive(&shared);
            }
        });

        match self.inner.services.isolator.spawn_without_initiator(task) {
            Ok(handle) => {
                let mut locked = lock_state(state);
                locked.run = Some(handle);
                locked.scheduling = false;
            }
            Err(error) => {
                lock_state(state).scheduling = false;
                let agent_id = lock_state(state).agent.id();
                self.warn(format!(
                    "goal-round-driver: could not start driver for agent \"{agent_id}\": {}",
                    render_thrown(&error)
                ));
                self.disarm(state);
            }
        }
    }

    pub fn agent_error(&self, agent: Arc<dyn AgentHandle>) {
        let state = self.state_for(agent);
        self.disarm(&state);
    }

    pub fn agent_disposed(&self, agent: &Arc<dyn AgentHandle>) {
        self.inner
            .states
            .lock()
            .expect("goal-round-driver states poisoned")
            .remove(&state_key(agent));
    }

    pub fn agent_created(&self, agent: Arc<dyn AgentHandle>) {
        let state = self.state_for(agent);
        let mut locked = lock_state(&state);
        locked.attempt = None;
        locked.competing_queued = false;
        locked.needs_checkpoint = false;
    }

    /// `agent/status`: only the idle edge performs cancellation settlement and scheduling.
    pub fn agent_status(&self, agent: Arc<dyn AgentHandle>, status: AgentRuntimeStatus) {
        if status != AgentRuntimeStatus::Idle {
            return;
        }
        let state = self.state_for(agent.clone());
        let attempt = {
            let mut locked = lock_state(&state);
            locked.competing_queued = false;
            locked.attempt.clone()
        };
        let goal = self.current_goal(&agent).ok().flatten();
        let pause = attempt.as_ref().is_some_and(|attempt| {
            matches!(attempt.phase, RoundPhase::Queued | RoundPhase::Claimed) || attempt.cancelled
        }) && goal.as_ref().is_some_and(|goal| {
            goal.phase == GoalPhase::Active
                && goal.activation == GoalActivation::Armed
                && attempt.as_ref().is_some_and(|attempt| {
                    attempt.goal_id == goal.id && attempt.revision == goal.revision
                })
        });
        if pause || matches!(attempt.as_ref().map(|a| a.phase), Some(RoundPhase::Queued)) {
            lock_state(&state).attempt = None;
            let result: Result<()> = (|| {
                if let Some(attempt) = &attempt {
                    if attempt.phase == RoundPhase::Queued {
                        agent.inbox_remove(&attempt.message_id)?;
                    }
                    if pause {
                        if let Some(goal) = &goal {
                            self.inner.services.goals.pause(&agent, &goal_ref(goal))?;
                        }
                    }
                }
                Ok(())
            })();
            if let Err(error) = result {
                self.warn(format!(
                    "goal-round-driver: could not settle cancelled goal round for agent \"{}\": {}",
                    agent.id(),
                    render_thrown(&error)
                ));
                self.disarm(&state);
            }
        }
        self.request_drive(&state);
    }

    /// `goal/changed`: checkpoint every mutation and abort host-initiated pauses.
    pub fn goal_changed(&self, agent: Arc<dyn AgentHandle>, change: GoalChanged) {
        let state = self.state_for(agent.clone());
        lock_state(&state).needs_checkpoint = true;
        if change.operation == GoalOperation::Pause
            && agent.status() == AgentRuntimeStatus::Running
            && !self.inner.services.agents.current_initiator_is(&agent)
        {
            let _ = agent.cancel(CancelCause::User, CancelOptions { keep_inbox: true });
        }
        self.request_drive(&state);
    }

    pub fn inbox_inserted(&self, agent: Arc<dyn AgentHandle>, message: &UserMessage) {
        if !agent.inbox_next_turn_contains(&message.id) {
            return;
        }
        let state = self.state_for(agent);
        let mut locked = lock_state(&state);
        if let Some(attempt) = &locked.attempt
            && same_queued(&message.content, &message.source, attempt)
        {
            return;
        }
        locked.competing_queued = true;
        if let Some(attempt) = locked.attempt.as_mut()
            && attempt.phase == RoundPhase::Queued
        {
            attempt.stale = true;
        }
    }

    pub fn inbox_claimed(&self, agent: Arc<dyn AgentHandle>, message: &UserMessage) {
        let state = self.state_for(agent);
        let mut locked = lock_state(&state);
        if let Some(attempt) = locked.attempt.as_mut()
            && same_queued(&message.content, &message.source, attempt)
        {
            attempt.phase = RoundPhase::Claimed;
        }
    }

    pub fn inbox_discarded(&self, agent: Arc<dyn AgentHandle>, message: &UserMessage) {
        let state = self.state_for(agent);
        let mut locked = lock_state(&state);
        if let Some(attempt) = locked.attempt.as_mut()
            && same_queued(&message.content, &message.source, attempt)
        {
            attempt.cancelled = true;
        }
    }

    /// `session/event`: user-message admission and terminal turn outcomes.
    pub fn session_event(
        &self,
        agent: Arc<dyn AgentHandle>,
        session: Arc<dyn SessionHandle>,
        event: DriverSessionEvent,
    ) {
        if agent.session().id() != session.id() || !self.inner.services.agents.is_current(&agent) {
            return;
        }
        let state = self.state_for(agent);
        match event {
            DriverSessionEvent::UserMessage { message_id } => {
                let mut locked = lock_state(&state);
                if locked
                    .attempt
                    .as_ref()
                    .is_some_and(|attempt| attempt.message_id == message_id)
                {
                    if let Some(attempt) = locked.attempt.as_mut() {
                        attempt.phase = RoundPhase::Admitted;
                    }
                }
            }
            DriverSessionEvent::TurnEnd { reason } => match reason {
                TurnEndReason::MaxTokens => self.disarm(&state),
                TurnEndReason::Aborted(abort_reason) => {
                    if abort_reason == AbortReason::Disposed {
                        self.disarm(&state);
                        return;
                    }
                    let affects_attempt = {
                        let locked = lock_state(&state);
                        matches!(
                            locked.attempt.as_ref().map(|attempt| attempt.phase),
                            Some(RoundPhase::Claimed | RoundPhase::Admitted)
                        )
                    };
                    if affects_attempt {
                        if let Some(attempt) = lock_state(&state).attempt.as_mut() {
                            attempt.cancelled = true;
                        }
                    } else {
                        self.disarm(&state);
                    }
                }
                TurnEndReason::Completed | TurnEndReason::Other => {}
            },
            DriverSessionEvent::Other => {}
        }
    }

    fn valid_reservation(
        &self,
        state: &SharedState,
        content: &[ContentBlock],
        source: &GoalMessageSource,
    ) -> Result<bool> {
        let (active, attempt_valid, agent) = {
            let locked = lock_state(state);
            (
                self.inner.fiber_active.load(Ordering::SeqCst) && !locked.stopping,
                locked.attempt.as_ref().is_some_and(|attempt| {
                    attempt.phase == RoundPhase::Claimed
                        && !attempt.stale
                        && same_queued(content, &MessageSource::Goal(source.clone()), attempt)
                }),
                locked.agent.clone(),
            )
        };
        if !active || !attempt_valid {
            return Ok(false);
        }
        let Some(goal) = self.current_goal(&agent)? else {
            return Ok(false);
        };
        Ok(goal.id == source.goal_id
            && goal.revision == source.revision
            && goal.phase == GoalPhase::Active
            && goal.activation == GoalActivation::Armed
            && source.round == goal.rounds_started + 1)
    }

    /// `agent/pre-step` waterfall listener. The `next` closure is exactly the
    /// downstream chain for this proposal; returning without calling it rejects.
    pub async fn pre_step<F, Fut>(
        &self,
        agent: Arc<dyn AgentHandle>,
        messages: Vec<UserMessage>,
        signal: PreStepSignal,
        next: F,
    ) -> Result<PreStepDecision>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<PreStepDecision>>,
    {
        let Some(submitted) = messages
            .iter()
            .find(|message| is_goal_round_source(&message.source))
            .cloned()
        else {
            return next().await;
        };
        let Some(source) = submitted.source.as_goal().cloned() else {
            return next().await;
        };
        let state = self.state_for(agent.clone());
        let mut valid = match self.valid_reservation(&state, &submitted.content, &source) {
            Ok(valid) => valid,
            Err(error) => {
                self.warn(format!(
                    "goal-round-driver: pre-step check failed for agent \"{}\": {}",
                    agent.id(),
                    render_thrown(&error)
                ));
                self.disarm(&state);
                false
            }
        };
        if !valid {
            let mut locked = lock_state(&state);
            if let Some(attempt) = locked.attempt.as_mut()
                && same_round(&source, &attempt.identity())
            {
                attempt.stale = true;
                locked.attempt = None;
            }
            drop(locked);
            Self::restore_other_claimed(&agent, &messages, &submitted.id)?;
            self.request_drive(&state);
            return Ok(PreStepDecision::Reject);
        }

        let decision = match next().await {
            Ok(decision) => decision,
            Err(error) => {
                if signal.aborted() {
                    return Err(error);
                }
                lock_state(&state).attempt = None;
                self.request_drive(&state);
                return Err(error);
            }
        };
        if signal.aborted() {
            if let PreStepDecision::Enter { messages, .. } = &decision {
                Self::restore_other_claimed(&agent, messages, &submitted.id)?;
            }
            return Ok(decision);
        }
        if decision == PreStepDecision::Reject {
            lock_state(&state).attempt = None;
            if let Some(goal) = self.current_goal(&agent)?
                && goal.id == source.goal_id
                && goal.revision == source.revision
                && goal.phase == GoalPhase::Active
                && goal.activation == GoalActivation::Armed
            {
                self.inner.services.goals.block(
                    &agent,
                    &goal_ref(&goal),
                    GoalBlockReason {
                        code: "prompt-rejected".to_owned(),
                        message: "Goal round was rejected before entering its step.".to_owned(),
                    },
                )?;
            }
            return Ok(decision);
        }

        valid = match self.valid_reservation(&state, &submitted.content, &source) {
            Ok(valid) => valid,
            Err(error) => {
                self.warn(format!(
                    "goal-round-driver: post-decision check failed for agent \"{}\": {}",
                    agent.id(),
                    render_thrown(&error)
                ));
                self.disarm(&state);
                false
            }
        };
        if !valid {
            lock_state(&state).attempt = None;
            if let PreStepDecision::Enter { messages, .. } = &decision {
                Self::restore_other_claimed(&agent, messages, &submitted.id)?;
            }
            self.request_drive(&state);
            return Ok(PreStepDecision::Reject);
        }
        match decision {
            PreStepDecision::Enter { messages, .. } => Ok(PreStepDecision::Enter {
                messages,
                starts_request_series: true,
            }),
            PreStepDecision::Reject => Ok(PreStepDecision::Reject),
        }
    }

    /// Disarm every lifecycle, cancel automatic rounds owned by this plugin,
    /// release descendant joins, and await agent-local scheduler tasks.
    pub async fn shutdown(&self) {
        self.inner.fiber_active.store(false, Ordering::SeqCst);
        self.inner.unloading.send_replace(true);
        let states: Vec<SharedState> = self
            .inner
            .states
            .lock()
            .expect("goal-round-driver states poisoned")
            .values()
            .cloned()
            .collect();
        let mut waits: Vec<BoxFuture<()>> = Vec::new();
        for state in states {
            let (agent, has_attempt, run) = {
                let mut locked = lock_state(&state);
                locked.stopping = true;
                if let Some(attempt) = locked.attempt.as_mut() {
                    attempt.stale = true;
                }
                (
                    locked.agent.clone(),
                    locked.attempt.is_some(),
                    locked.run.take(),
                )
            };
            self.disarm(&state);
            if has_attempt && agent.status() == AgentRuntimeStatus::Running {
                let _ = agent.cancel(CancelCause::Parent, CancelOptions::default());
                waits.push(agent.when_idle());
            }
            if let Some(run) = run {
                waits.push(Box::pin(async move {
                    let _ = run.await;
                }));
            }
        }
        join_all(waits).await;
        self.inner
            .states
            .lock()
            .expect("goal-round-driver states poisoned")
            .clear();
    }
}

/// Construct the function-plugin driver instance. This is the Rust equivalent
/// of the TypeScript exported `apply` body up to event registration; the event
/// registry adapter is intentionally outside this owned unit because the Rust
/// Cordis substrate does not yet expose scoped/waterfall listener registration.
pub fn apply(services: DriverServices) -> GoalRoundDriver {
    let driver = GoalRoundDriver::new(services);
    // Loading a lifecycle driver over existing agents never inherits hidden
    // automatic authority from an earlier producer instance.
    for agent in driver.inner.services.agents.list() {
        let state = driver.state_for(agent);
        driver.disarm(&state);
    }
    driver
}
