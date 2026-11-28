//! Same-session goal domain service: event-sourced state, compare-and-set
//! mutations, and process-local continuation activation.
//!
//! Rust port of `packages/goal/goal/src/index.ts`.
//!
//! Cross-lane facades (documented, narrow):
//! - [`GoalAgent`]: the exact live agent whose session owns the goal log.
//! - [`GoalSessionStore`]: the `ctx.agents` liveness check.
//! - [`GoalProjectionStore`]: the `goal` projection read surface.

use super::types::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Narrow cross-lane facade for the exact live agent.
pub trait GoalAgent: Send + Sync {
    fn id(&self) -> &str;
    /// Append one durable `goal/change` event; returns its sequence number.
    fn append_goal_change(&self, change: &GoalChangeMeta) -> u64;
    /// Current log length, the pre-append offset.
    fn current_seq(&self) -> u64;
}

/// Narrow cross-lane facade for the agent registry liveness check.
pub trait GoalAgentRegistry: Send + Sync {
    fn is_live(&self, agent: &Arc<dyn GoalAgent>) -> bool;
}

/// Narrow cross-lane facade for the durable `goal` projection read.
pub trait GoalProjectionStore: Send + Sync {
    fn state_of(&self, agent_id: &str) -> GoalProjectionState;
}

/// Validate a caller-visible positive safe-integer round cap.
pub fn resolve_max_goal_rounds(value: u64) -> Result<u64, GoalError> {
    if value < 1 {
        return Err(GoalError::new(
            "maxGoalRounds must be a positive safe integer",
            "GOAL_INVALID_MAX_ROUNDS",
        ));
    }
    Ok(value)
}

/// Validate and normalize an objective at the domain boundary.
pub fn resolve_objective(value: &str) -> Result<String, GoalError> {
    if value.trim().is_empty() {
        return Err(GoalError::new(
            "goal objective must be a non-empty string",
            "GOAL_INVALID_OBJECTIVE",
        ));
    }
    Ok(value.trim().to_string())
}

/// Validate and detach one policy-owned blocker explanation.
pub fn resolve_block_reason(code: &str, message: &str) -> Result<GoalBlockReason, GoalError> {
    let valid_code = {
        let mut segments = code.split('-');
        let first = segments.next().unwrap_or("");
        !first.is_empty()
            && first.chars().next().is_some_and(|c| c.is_ascii_lowercase())
            && first
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && segments.all(|s| {
                !s.is_empty()
                    && s.chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            })
    };
    if !valid_code || message.trim().is_empty() {
        return Err(GoalError::new(
            "goal block reason requires a lower-kebab-case code and a non-empty message",
            "GOAL_INVALID_BLOCK_REASON",
        ));
    }
    Ok(GoalBlockReason {
        code: code.to_string(),
        message: message.trim().to_string(),
    })
}

/// Deployment defaults for goal creation.
#[derive(Debug, Clone, Copy)]
pub struct GoalServiceConfig {
    /// Total rounds used when a create request omits its own cap.
    pub default_max_goal_rounds: u64,
}

impl Default for GoalServiceConfig {
    fn default() -> Self {
        Self {
            default_max_goal_rounds: 256,
        }
    }
}

struct RuntimeState {
    activation: GoalActivation,
}

impl Default for RuntimeState {
    fn default() -> Self {
        Self {
            activation: GoalActivation::Disarmed,
        }
    }
}

/// Goal service backed exclusively by the owning session log.
pub struct GoalService {
    config: GoalServiceConfig,
    registry: Arc<dyn GoalAgentRegistry>,
    projections: Arc<dyn GoalProjectionStore>,
    runtime: Mutex<HashMap<String, RuntimeState>>,
    /// Live-notification sink for `goal/changed` emits; the integration
    /// layer forwards to the scoped cordis event.
    changed_listeners: Mutex<Vec<Box<dyn Fn(&str, &GoalChanged) + Send + Sync>>>,
    activation_listeners:
        Mutex<Vec<Box<dyn Fn(&str, Option<(GoalId, u64, GoalActivation)>) + Send + Sync>>>,
}

impl GoalService {
    pub fn new(
        config: GoalServiceConfig,
        registry: Arc<dyn GoalAgentRegistry>,
        projections: Arc<dyn GoalProjectionStore>,
    ) -> Result<Arc<Self>, GoalError> {
        resolve_max_goal_rounds(config.default_max_goal_rounds)?;
        Ok(Arc::new(Self {
            config,
            registry,
            projections,
            runtime: Mutex::new(HashMap::new()),
            changed_listeners: Mutex::new(Vec::new()),
            activation_listeners: Mutex::new(Vec::new()),
        }))
    }

    /// Subscribe to `goal/changed` live notifications.
    pub fn on_changed(&self, listener: Box<dyn Fn(&str, &GoalChanged) + Send + Sync>) {
        self.changed_listeners
            .lock()
            .expect("listeners poisoned")
            .push(listener);
    }

    /// Subscribe to `goal/activation-changed` process-local notifications.
    pub fn on_activation_changed(
        &self,
        listener: Box<dyn Fn(&str, Option<(GoalId, u64, GoalActivation)>) + Send + Sync>,
    ) {
        self.activation_listeners
            .lock()
            .expect("listeners poisoned")
            .push(listener);
    }

    fn assert_live(&self, agent: &Arc<dyn GoalAgent>) -> Result<(), GoalError> {
        if !self.registry.is_live(agent) {
            return Err(GoalError::new(
                format!("agent \"{}\" is not live in this registry", agent.id()),
                "GOAL_AGENT_NOT_LIVE",
            ));
        }
        Ok(())
    }

    /// Read the current durable projection maintained by the registry.
    fn state(&self, agent: &Arc<dyn GoalAgent>) -> Result<Option<GoalProjection>, GoalError> {
        let state = self.projections.state_of(agent.id());
        if let Some(failure) = state.failure {
            return Err(GoalError::new(failure, "GOAL_STATE_CORRUPT"));
        }
        Ok(state.current)
    }

    fn activation_of(&self, agent_id: &str) -> GoalActivation {
        self.runtime
            .lock()
            .expect("runtime poisoned")
            .get(agent_id)
            .map_or(GoalActivation::Disarmed, |state| state.activation)
    }

    /// Publish one process-local activation edge when it actually changes.
    pub fn set_activation(&self, agent: &Arc<dyn GoalAgent>, activation: GoalActivation) {
        let changed = {
            let mut runtime = self.runtime.lock().expect("runtime poisoned");
            let state = runtime.entry(agent.id().to_string()).or_default();
            if state.activation == activation {
                false
            } else {
                state.activation = activation;
                true
            }
        };
        if !changed {
            return;
        }
        let projection = self.projections.state_of(agent.id());
        if projection.failure.is_some() {
            return;
        }
        let payload = projection
            .current
            .as_ref()
            .map(|current| (current.goal.id.clone(), current.goal.revision, activation));
        for listener in self
            .activation_listeners
            .lock()
            .expect("listeners poisoned")
            .iter()
        {
            listener(agent.id(), payload.clone());
        }
    }

    fn view(&self, state: Option<&GoalProjection>, agent_id: &str) -> Option<GoalView> {
        state.map(|state| GoalView {
            snapshot: state.goal.clone(),
            rounds_started: state.rounds_started,
            created_at: state.created_at,
            updated_at: state.updated_at,
            activation: self.activation_of(agent_id),
        })
    }

    /// Read the current goal for one exact live agent.
    pub fn get(&self, agent: &Arc<dyn GoalAgent>) -> Result<Option<GoalView>, GoalError> {
        self.assert_live(agent)?;
        Ok(self.view(self.state(agent)?.as_ref(), agent.id()))
    }

    /// Remove process-local continuation authority without changing durable
    /// goal phase or revision.
    pub fn disarm(&self, agent: &Arc<dyn GoalAgent>) -> Result<Option<GoalView>, GoalError> {
        self.assert_live(agent)?;
        self.set_activation(agent, GoalActivation::Disarmed);
        Ok(self.view(self.state(agent)?.as_ref(), agent.id()))
    }

    fn expect_current<'a>(
        &self,
        state: &'a Option<GoalProjection>,
        r#ref: &GoalRef,
    ) -> Result<&'a GoalProjection, GoalError> {
        let Some(state) = state.as_ref() else {
            return Err(GoalError::new("no current goal", "GOAL_NOT_FOUND"));
        };
        let current = &state.goal;
        if r#ref.id != current.id || r#ref.revision != current.revision {
            return Err(GoalError::new(
                format!(
                    "stale goal ref \"{}\" revision {}; current is \"{}\" revision {}",
                    r#ref.id, r#ref.revision, current.id, current.revision
                ),
                "GOAL_STALE_REVISION",
            ));
        }
        Ok(state)
    }

    /// Clamp a current goal's next timestamp across backward wall-clock
    /// movement.
    fn next_mutation_time(state: &GoalProjection, now: f64) -> f64 {
        now.max(state.updated_at)
    }

    fn commit(
        &self,
        agent: &Arc<dyn GoalAgent>,
        change: GoalChangeMeta,
        activation: GoalActivation,
    ) {
        agent.append_goal_change(&change);
        self.set_activation(agent, activation);
        let r#ref = super::fold::goal_change_ref(&change);
        let state = self.projections.state_of(agent.id());
        let goal = self.view(state.current.as_ref(), agent.id());
        let notification = GoalChanged {
            operation: change.operation(),
            r#ref,
            goal,
        };
        for listener in self
            .changed_listeners
            .lock()
            .expect("listeners poisoned")
            .iter()
        {
            listener(agent.id(), &notification);
        }
    }

    fn commit_snapshot(
        &self,
        agent: &Arc<dyn GoalAgent>,
        operation: GoalOperation,
        goal: GoalSnapshot,
        rounds_started: u64,
        created_at: f64,
        updated_at: f64,
        activation: GoalActivation,
        now: f64,
    ) -> GoalView {
        let _ = now;
        let change = GoalChangeMeta::Snapshot(GoalSnapshotChangeMeta {
            operation,
            goal: goal.clone(),
            rounds_started,
            created_at,
            updated_at,
        });
        self.commit(agent, change, activation);
        GoalView {
            snapshot: goal,
            rounds_started,
            created_at,
            updated_at,
            activation,
        }
    }

    /// Create and arm a goal. A completed goal may be replaced; every other
    /// current phase must be cleared or resumed instead.
    pub fn create(
        &self,
        agent: &Arc<dyn GoalAgent>,
        request: &CreateGoalRequest,
        now: f64,
        id: GoalId,
    ) -> Result<GoalView, GoalError> {
        self.assert_live(agent)?;
        let objective = resolve_objective(&request.objective)?;
        let max_goal_rounds = resolve_max_goal_rounds(
            request
                .max_goal_rounds
                .unwrap_or(self.config.default_max_goal_rounds),
        )?;
        let state = self.state(agent)?;
        if let Some(current) = state.as_ref() {
            if current.goal.phase != GoalPhase::Complete {
                return Err(GoalError::new(
                    format!(
                        "goal \"{}\" already exists with phase \"{}\"",
                        current.goal.id,
                        current.goal.phase.as_str()
                    ),
                    "GOAL_ALREADY_EXISTS",
                ));
            }
        }
        let goal = GoalSnapshot {
            id,
            revision: 1,
            objective,
            phase: GoalPhase::Active,
            blocked_reason: None,
            max_goal_rounds,
        };
        Ok(self.commit_snapshot(
            agent,
            GoalOperation::Create,
            goal,
            0,
            now,
            now,
            GoalActivation::Armed,
            now,
        ))
    }

    /// Edit objective and/or round cap without changing phase.
    pub fn edit(
        &self,
        agent: &Arc<dyn GoalAgent>,
        r#ref: &GoalRef,
        request: &EditGoalRequest,
        now: f64,
    ) -> Result<GoalView, GoalError> {
        self.assert_live(agent)?;
        let state = self.state(agent)?;
        let current_state = self.expect_current(&state, r#ref)?.clone();
        let current = current_state.goal.clone();
        if request.objective.is_none() && request.max_goal_rounds.is_none() {
            return Err(GoalError::new(
                "goal edit requires objective and/or maxGoalRounds",
                "GOAL_INVALID_EDIT",
            ));
        }
        let mut goal = current.clone();
        goal.revision += 1;
        if let Some(objective) = &request.objective {
            goal.objective = resolve_objective(objective)?;
        }
        if let Some(rounds) = request.max_goal_rounds {
            goal.max_goal_rounds = resolve_max_goal_rounds(rounds)?;
        }
        let activation = self.activation_of(agent.id());
        let updated_at = Self::next_mutation_time(&current_state, now);
        Ok(self.commit_snapshot(
            agent,
            GoalOperation::Edit,
            goal,
            current_state.rounds_started,
            current_state.created_at,
            updated_at,
            activation,
            now,
        ))
    }

    fn with_phase(current: &GoalSnapshot, phase: GoalPhase) -> GoalSnapshot {
        GoalSnapshot {
            id: current.id.clone(),
            revision: current.revision + 1,
            objective: current.objective.clone(),
            phase,
            blocked_reason: None,
            max_goal_rounds: current.max_goal_rounds,
        }
    }

    fn transition_error(
        current: &GoalSnapshot,
        operation: GoalOperation,
        allowed: &[GoalPhase],
    ) -> GoalError {
        let allowed_text = allowed
            .iter()
            .map(|phase| phase.as_str())
            .collect::<Vec<_>>()
            .join(" or ");
        GoalError::new(
            format!(
                "cannot {} goal \"{}\" from phase \"{}\"; expected {allowed_text}",
                operation.as_str(),
                current.id,
                current.phase.as_str()
            ),
            "GOAL_INVALID_TRANSITION",
        )
    }

    fn transition(
        &self,
        agent: &Arc<dyn GoalAgent>,
        r#ref: &GoalRef,
        operation: GoalOperation,
        allowed: &[GoalPhase],
        phase: GoalPhase,
        activation: GoalActivation,
        now: f64,
    ) -> Result<GoalView, GoalError> {
        self.assert_live(agent)?;
        let state = self.state(agent)?;
        let current_state = self.expect_current(&state, r#ref)?.clone();
        let current = current_state.goal.clone();
        if !allowed.contains(&current.phase) {
            return Err(Self::transition_error(&current, operation, allowed));
        }
        let updated_at = Self::next_mutation_time(&current_state, now);
        Ok(self.commit_snapshot(
            agent,
            operation,
            Self::with_phase(&current, phase),
            current_state.rounds_started,
            current_state.created_at,
            updated_at,
            activation,
            now,
        ))
    }

    /// Pause an active goal and disarm automatic continuation.
    pub fn pause(
        &self,
        agent: &Arc<dyn GoalAgent>,
        r#ref: &GoalRef,
        now: f64,
    ) -> Result<GoalView, GoalError> {
        self.transition(
            agent,
            r#ref,
            GoalOperation::Pause,
            &[GoalPhase::Active],
            GoalPhase::Paused,
            GoalActivation::Disarmed,
            now,
        )
    }

    /// Resume and arm a stopped goal, or rearm an active goal after a
    /// session-start edge, while its round budget still has capacity.
    pub fn resume(
        &self,
        agent: &Arc<dyn GoalAgent>,
        r#ref: &GoalRef,
        now: f64,
    ) -> Result<GoalView, GoalError> {
        self.assert_live(agent)?;
        let state = self.state(agent)?;
        let current_state = self.expect_current(&state, r#ref)?.clone();
        let current = current_state.goal.clone();
        let resumable = matches!(
            current.phase,
            GoalPhase::Active | GoalPhase::Paused | GoalPhase::Blocked
        );
        if !resumable {
            return Err(Self::transition_error(
                &current,
                GoalOperation::Resume,
                &[GoalPhase::Active, GoalPhase::Paused, GoalPhase::Blocked],
            ));
        }
        if current.phase == GoalPhase::Active
            && self.activation_of(agent.id()) == GoalActivation::Armed
        {
            return Err(GoalError::new(
                format!("goal \"{}\" is already active and armed", current.id),
                "GOAL_INVALID_TRANSITION",
            ));
        }
        if current_state.rounds_started >= current.max_goal_rounds {
            return Err(GoalError::new(
                format!(
                    "goal \"{}\" exhausted {} goal rounds; increase maxGoalRounds before resuming",
                    current.id, current.max_goal_rounds
                ),
                "GOAL_INVALID_TRANSITION",
            ));
        }
        let updated_at = Self::next_mutation_time(&current_state, now);
        Ok(self.commit_snapshot(
            agent,
            GoalOperation::Resume,
            Self::with_phase(&current, GoalPhase::Active),
            current_state.rounds_started,
            current_state.created_at,
            updated_at,
            GoalActivation::Armed,
            now,
        ))
    }

    /// Mark a current non-complete goal complete and disarm it.
    pub fn complete(
        &self,
        agent: &Arc<dyn GoalAgent>,
        r#ref: &GoalRef,
        now: f64,
    ) -> Result<GoalView, GoalError> {
        self.transition(
            agent,
            r#ref,
            GoalOperation::Complete,
            &[GoalPhase::Active, GoalPhase::Paused, GoalPhase::Blocked],
            GoalPhase::Complete,
            GoalActivation::Disarmed,
            now,
        )
    }

    /// Mark an active goal blocked and disarm it.
    pub fn block(
        &self,
        agent: &Arc<dyn GoalAgent>,
        r#ref: &GoalRef,
        reason: &GoalBlockReason,
        now: f64,
    ) -> Result<GoalView, GoalError> {
        self.assert_live(agent)?;
        let state = self.state(agent)?;
        let current_state = self.expect_current(&state, r#ref)?.clone();
        let current = current_state.goal.clone();
        if current.phase != GoalPhase::Active {
            return Err(Self::transition_error(
                &current,
                GoalOperation::Block,
                &[GoalPhase::Active],
            ));
        }
        let validated = resolve_block_reason(&reason.code, &reason.message)?;
        let mut goal = Self::with_phase(&current, GoalPhase::Blocked);
        goal.blocked_reason = Some(validated);
        let updated_at = Self::next_mutation_time(&current_state, now);
        Ok(self.commit_snapshot(
            agent,
            GoalOperation::Block,
            goal,
            current_state.rounds_started,
            current_state.created_at,
            updated_at,
            GoalActivation::Disarmed,
            now,
        ))
    }

    /// Clear the current goal while retaining a durable tombstone and
    /// history. Returns the tombstone ref one past the cleared revision.
    pub fn clear(
        &self,
        agent: &Arc<dyn GoalAgent>,
        r#ref: &GoalRef,
        now: f64,
    ) -> Result<GoalRef, GoalError> {
        self.assert_live(agent)?;
        let state = self.state(agent)?;
        let current_state = self.expect_current(&state, r#ref)?.clone();
        let current = current_state.goal.clone();
        let tombstone = GoalRef {
            id: current.id.clone(),
            revision: current.revision + 1,
        };
        let change = GoalChangeMeta::Clear(GoalClearChangeMeta {
            cleared: tombstone.clone(),
            cleared_at: Self::next_mutation_time(&current_state, now),
        });
        self.commit(agent, change, GoalActivation::Disarmed);
        Ok(tombstone)
    }
}
