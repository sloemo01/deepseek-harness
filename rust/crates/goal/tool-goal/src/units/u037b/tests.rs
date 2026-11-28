use std::sync::{Arc, Mutex};

use dsh_prelude::serde_json::{Value, json};

use super::authority::{direct_human_input_for_test, matching_goal_round_for_test};
use super::*;

fn block_on<T>(future: impl Future<Output = T>) -> T {
    dsh_prelude::tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(future)
}

fn goal(
    id: &str,
    revision: u64,
    objective: &str,
    phase: GoalPhase,
    rounds_started: u64,
    activation: GoalActivation,
) -> GoalView {
    GoalView {
        id: id.into(),
        revision,
        objective: objective.into(),
        phase,
        blocked_reason: None,
        max_goal_rounds: 256,
        rounds_started,
        created_at: 1,
        updated_at: 1,
        activation,
    }
}

fn positive_safe_integer(value: f64) -> bool {
    value.is_finite() && value.fract() == 0.0 && value >= 1.0 && value <= MAX_SAFE_INTEGER
}

struct MemoryHost {
    live_instance: Mutex<String>,
    initiator_instance: Mutex<String>,
    open_turn_start_seq: Mutex<Option<u64>>,
    goal: Mutex<Option<GoalView>>,
    edits: Mutex<Vec<EditGoalRequest>>,
}

impl MemoryHost {
    fn new(open_turn_start_seq: Option<u64>, current_goal: Option<GoalView>) -> Self {
        Self {
            live_instance: Mutex::new("live".into()),
            initiator_instance: Mutex::new("live".into()),
            open_turn_start_seq: Mutex::new(open_turn_start_seq),
            goal: Mutex::new(current_goal),
            edits: Mutex::new(Vec::new()),
        }
    }

    fn expect_current(&self, reference: &GoalRef) -> Result<GoalView, HarnessError> {
        let current = self
            .goal
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| HarnessError::new("no current goal", "GOAL_NOT_FOUND"))?;
        if current.id != reference.id || current.revision != reference.revision {
            return Err(HarnessError::new(
                format!(
                    "stale goal ref \"{}\" revision {}; current is \"{}\" revision {}",
                    reference.id, reference.revision, current.id, current.revision
                ),
                "GOAL_STALE_REVISION",
            ));
        }
        Ok(current)
    }

    fn store(&self, mut next: GoalView, activation: GoalActivation) -> GoalView {
        next.revision += 1;
        next.updated_at += 1;
        next.activation = activation;
        *self.goal.lock().unwrap() = Some(next.clone());
        next
    }
}

impl GoalAgentAuthority for MemoryHost {
    fn is_live_agent(&self, agent: &AgentHandle) -> bool {
        *self.live_instance.lock().unwrap() == agent.instance_id
    }

    fn is_current_initiator(&self, agent: &AgentHandle) -> bool {
        *self.initiator_instance.lock().unwrap() == agent.instance_id
    }

    fn open_turn_start_seq(&self, _agent: &AgentHandle) -> Option<u64> {
        *self.open_turn_start_seq.lock().unwrap()
    }
}

impl GoalDomain for MemoryHost {
    fn get_goal(&self, _agent: &AgentHandle) -> Result<Option<GoalView>, HarnessError> {
        Ok(self.goal.lock().unwrap().clone())
    }

    fn create_goal(
        &self,
        _agent: &AgentHandle,
        request: CreateGoalRequest,
    ) -> Result<GoalView, HarnessError> {
        if request.objective.trim().is_empty() {
            return Err(HarnessError::new(
                "goal objective must be a non-empty string",
                "GOAL_INVALID_OBJECTIVE",
            ));
        }
        if let Some(cap) = request.max_goal_rounds
            && !positive_safe_integer(cap)
        {
            return Err(HarnessError::new(
                "maxGoalRounds must be a positive safe integer",
                "GOAL_INVALID_MAX_ROUNDS",
            ));
        }
        let created = GoalView {
            id: "goal-test".into(),
            revision: 1,
            objective: request.objective.trim().into(),
            phase: GoalPhase::Active,
            blocked_reason: None,
            max_goal_rounds: request.max_goal_rounds.unwrap_or(256.0) as u64,
            rounds_started: 0,
            created_at: 1,
            updated_at: 1,
            activation: GoalActivation::Armed,
        };
        *self.goal.lock().unwrap() = Some(created.clone());
        Ok(created)
    }

    fn edit_goal(
        &self,
        _agent: &AgentHandle,
        reference: &GoalRef,
        request: EditGoalRequest,
    ) -> Result<GoalView, HarnessError> {
        let current = self.expect_current(reference)?;
        self.edits.lock().unwrap().push(request.clone());
        if request.objective.is_none() && request.max_goal_rounds.is_none() {
            return Err(HarnessError::new(
                "goal edit requires objective and/or maxGoalRounds",
                "GOAL_INVALID_EDIT",
            ));
        }
        let mut next = current.clone();
        if let Some(objective) = request.objective {
            if objective.trim().is_empty() {
                return Err(HarnessError::new(
                    "goal objective must be a non-empty string",
                    "GOAL_INVALID_OBJECTIVE",
                ));
            }
            next.objective = objective.trim().into();
        }
        if let Some(cap) = request.max_goal_rounds {
            if !positive_safe_integer(cap) {
                return Err(HarnessError::new(
                    "maxGoalRounds must be a positive safe integer",
                    "GOAL_INVALID_MAX_ROUNDS",
                ));
            }
            next.max_goal_rounds = cap as u64;
        }
        Ok(self.store(next, current.activation))
    }

    fn pause_goal(
        &self,
        _agent: &AgentHandle,
        reference: &GoalRef,
    ) -> Result<GoalView, HarnessError> {
        let mut next = self.expect_current(reference)?;
        next.phase = GoalPhase::Paused;
        Ok(self.store(next, GoalActivation::Disarmed))
    }

    fn resume_goal(
        &self,
        _agent: &AgentHandle,
        reference: &GoalRef,
    ) -> Result<GoalView, HarnessError> {
        let mut next = self.expect_current(reference)?;
        next.phase = GoalPhase::Active;
        next.blocked_reason = None;
        Ok(self.store(next, GoalActivation::Armed))
    }

    fn complete_goal(
        &self,
        _agent: &AgentHandle,
        reference: &GoalRef,
    ) -> Result<GoalView, HarnessError> {
        let mut next = self.expect_current(reference)?;
        next.phase = GoalPhase::Complete;
        next.blocked_reason = None;
        Ok(self.store(next, GoalActivation::Disarmed))
    }

    fn block_goal(
        &self,
        _agent: &AgentHandle,
        reference: &GoalRef,
        reason: GoalBlockReason,
    ) -> Result<GoalView, HarnessError> {
        let mut next = self.expect_current(reference)?;
        next.phase = GoalPhase::Blocked;
        next.blocked_reason = Some(GoalBlockReason {
            code: reason.code,
            message: reason.message.trim().into(),
        });
        Ok(self.store(next, GoalActivation::Disarmed))
    }
}

fn user_events(source: Value) -> Vec<SessionEvent> {
    vec![
        SessionEvent::new(0, "turn/start", json!({ "turn": 1 })),
        SessionEvent::new(
            1,
            "user/message",
            json!({
                "role": "user",
                "content": [{ "type": "text", "text": "prompt" }],
                "source": source,
            }),
        ),
    ]
}

fn user_agent() -> AgentHandle {
    AgentHandle::new(
        "session-1",
        "live",
        AgentStatus::Running,
        None,
        user_events(json!({ "kind": "user" })),
    )
}

fn goal_round_agent(goal: &GoalView) -> AgentHandle {
    AgentHandle::new(
        "session-1",
        "live",
        AgentStatus::Running,
        None,
        user_events(json!({
            "kind": "goal",
            "goalId": goal.id,
            "revision": goal.revision,
            "round": goal.rounds_started,
        })),
    )
}

fn runtime(host: Arc<MemoryHost>) -> GoalToolDispatcher {
    let trait_host: Arc<dyn GoalToolHost> = host;
    GoalToolDispatcher::new(
        trait_host,
        ResolvedConfig {
            blocked_after_consecutive_rounds: 3,
        },
    )
}

fn update_args(goal: &GoalView, action: UpdateAction) -> UpdateGoalArgs {
    UpdateGoalArgs {
        goal_id: goal.id.clone(),
        revision: goal.revision as f64,
        action,
        objective: None,
        max_goal_rounds: None,
        blocked_reason: None,
    }
}

#[test]
fn config_guidance_and_system_prompt_are_exact() {
    assert_eq!(
        resolve_config(Config::default()).unwrap(),
        ResolvedConfig {
            blocked_after_consecutive_rounds: 3,
        }
    );
    assert_eq!(
        resolve_config(Config {
            blocked_after_consecutive_rounds: Some(5.0),
        })
        .unwrap()
        .blocked_after_consecutive_rounds,
        5
    );
    for invalid in [0.0, -1.0, 1.5, f64::INFINITY] {
        assert_eq!(
            resolve_config(Config {
                blocked_after_consecutive_rounds: Some(invalid),
            })
            .unwrap_err()
            .to_string(),
            "blockedAfterConsecutiveRounds must be a positive safe integer"
        );
    }

    assert_eq!(
        guidance(5),
        "create_goal may infer goal intent from a direct human request in any language. After session resume or fork, an active goal is disarmed: when a human asks to continue or resume in any wording or language, use update_goal action resume to rearm it. Mark complete only when the objective is actually achieved. Mark blocked only after the same blocking condition persists for at least 5 consecutive goal rounds, and report that concrete condition in blocked_reason; difficulty, uncertainty, or useful remaining work is not blocked."
    );
    let section = system_prompt_section(ResolvedConfig {
        blocked_after_consecutive_rounds: 5,
    });
    assert_eq!(section.name, "tool:goal");
    assert_eq!(section.order, 2400);
    assert!(section.text.contains("at least 5 consecutive goal rounds"));
    assert_eq!(
        section.retirement,
        "The goal-management tools are no longer available. Their guidance no longer applies."
    );
    assert_eq!(PLUGIN_NAME, "tool-goal");
    assert_eq!(PLUGIN_INJECT, ["agents", "goals", "tools", "systemPrompt"]);

    for input in [
        Value::Null,
        json!({}),
        json!({ "blockedAfterConsecutiveRounds": null }),
    ] {
        assert_eq!(
            normalize_loader_config(&input).unwrap(),
            Config {
                blocked_after_consecutive_rounds: Some(3.0),
            }
        );
    }
    assert_eq!(
        normalize_loader_config(&json!({ "blockedAfterConsecutiveRounds": 5, "extra": true }))
            .unwrap(),
        Config {
            blocked_after_consecutive_rounds: Some(5.0),
        }
    );
    assert_eq!(
        normalize_loader_config(&json!({ "blockedAfterConsecutiveRounds": 1.5 }))
            .unwrap_err()
            .to_string(),
        "$.blockedAfterConsecutiveRounds expected number multiple of 1 but got 1.5"
    );
    assert_eq!(
        normalize_loader_config(&json!({ "blockedAfterConsecutiveRounds": 0 }))
            .unwrap_err()
            .to_string(),
        "$.blockedAfterConsecutiveRounds expected number >= 1 but got 0"
    );
    assert_eq!(
        normalize_loader_config(&json!({ "blockedAfterConsecutiveRounds": "x" }))
            .unwrap_err()
            .to_string(),
        "$.blockedAfterConsecutiveRounds expected number but got x"
    );
}

#[test]
fn compact_goal_output_matches_native_json() {
    let empty = goal_value(None);
    assert_eq!(
        dsh_prelude::serde_json::to_string(&empty).unwrap(),
        "{\"goal\":null}"
    );
    assert_eq!(
        render_goal_output(&empty),
        vec![ContentBlock::Text {
            text: "{\"goal\":null}".into(),
        }]
    );

    let mut view = goal(
        "goal-1",
        2,
        "ship",
        GoalPhase::Blocked,
        3,
        GoalActivation::Disarmed,
    );
    view.max_goal_rounds = 8;
    view.blocked_reason = Some(GoalBlockReason {
        code: "model-reported".into(),
        message: "waiting".into(),
    });
    let value = goal_value(Some(&view));
    assert_eq!(
        dsh_prelude::serde_json::to_string(&value).unwrap(),
        "{\"goal\":{\"id\":\"goal-1\",\"revision\":2,\"objective\":\"ship\",\"phase\":\"blocked\",\"roundsStarted\":3,\"maxGoalRounds\":8,\"blockedReason\":{\"code\":\"model-reported\",\"message\":\"waiting\"}},\"activation\":\"disarmed\"}"
    );

    let schema = goal_output_schema();
    assert_eq!(schema["oneOf"][0]["required"], json!(["goal"]));
    assert_eq!(
        schema["oneOf"][1]["properties"]["goal"]["required"],
        json!([
            "id",
            "revision",
            "objective",
            "phase",
            "roundsStarted",
            "maxGoalRounds"
        ])
    );
    assert_eq!(
        schema["oneOf"][1]["properties"]["activation"]["enum"],
        json!(["armed", "disarmed"])
    );
}

#[test]
fn wrapup_context_is_byte_exact_for_complete_and_blocked() {
    let complete = render_wrapup_context("pause cleanly", None);
    assert_eq!(
        complete,
        vec![ContentBlock::Text {
            text: "<goal_complete>\nObjective: \"pause cleanly\"\nThe goal is marked complete and this autonomous run is ending. Write the closing message to the user now: state the outcome, summarize what was done and how it was verified, and point to the concrete results (files, commits, or other artifacts). Report only what earlier rounds and tool results in this session actually establish; when a detail is not in the session, say so instead of inventing it. Note anything the user should review or do next. Address the user directly. Do not call any more tools in this run; further work waits for the user's next instruction.\n</goal_complete>".into(),
        }]
    );

    let blocked = render_wrapup_context("objective \"quoted\"", Some("need a credential"));
    assert_eq!(
        blocked,
        vec![ContentBlock::Text {
            text: "<goal_blocked>\nObjective: \"objective \\\"quoted\\\"\"\nBlocked: \"need a credential\"\nThe goal is marked blocked and this autonomous run is ending. Write the closing message to the user now: state what has been completed so far, describe the concrete blocking condition and what you tried, and say exactly what you need from the user to continue. Report only what earlier rounds and tool results in this session actually establish; when a detail is not in the session, say so instead of inventing it. Address the user directly. Do not call any more tools in this run; further work waits for the user's next instruction.\n</goal_blocked>".into(),
        }]
    );
}

#[test]
fn generic_presentations_validate_softly_and_choose_exact_raw_input() {
    assert_eq!(
        present_get_goal_call(&json!({})).unwrap(),
        GenericCallView {
            card: "generic".into(),
            title: "Read current goal".into(),
            kind: "read".into(),
            raw_input: None,
        }
    );
    assert_eq!(
        present_create_goal_call(&json!({ "objective": "ship" }))
            .unwrap()
            .raw_input,
        Some(json!("ship"))
    );
    assert_eq!(
        present_update_goal_call(&json!({
            "goal_id": "goal-1", "revision": 2, "action": "blocked",
            "blocked_reason": "Waiting for a human choice."
        }))
        .unwrap(),
        GenericCallView {
            card: "generic".into(),
            title: "Mark goal".into(),
            kind: "other".into(),
            raw_input: Some(json!("Waiting for a human choice.")),
        }
    );
    assert_eq!(
        present_update_goal_call(&json!({
            "goal_id": "goal-1", "revision": 2, "action": "edit",
            "objective": "ship", "max_goal_rounds": 0, "blocked_reason": ""
        }))
        .unwrap()
        .raw_input,
        Some(json!("ship"))
    );
    assert_eq!(
        present_update_goal_call(&json!({
            "goal_id": "goal-1", "revision": 2, "action": "edit",
            "objective": "", "max_goal_rounds": 8, "blocked_reason": ""
        }))
        .unwrap()
        .raw_input,
        Some(json!(8))
    );
    assert_eq!(
        present_update_goal_call(&json!({
            "goal_id": "goal-1", "revision": 2, "action": "resume",
            "objective": "", "max_goal_rounds": 0, "blocked_reason": ""
        }))
        .unwrap(),
        GenericCallView {
            card: "generic".into(),
            title: "Resume goal".into(),
            kind: "other".into(),
            raw_input: Some(json!("goal-1")),
        }
    );
    assert!(present_update_goal_call(&json!({ "wrong": true })).is_none());
    assert!(present_create_goal_call(&json!({ "objective": null })).is_none());

    assert_eq!(
        validate_update_goal_args(&json!({ "wrong": true })),
        vec![
            "missing required property \"goal_id\"",
            "missing required property \"revision\"",
            "missing required property \"action\"",
        ]
    );
    assert_eq!(
        validate_update_goal_args(&json!({
            "goal_id": 1, "revision": "2", "action": "bad",
            "objective": 3, "max_goal_rounds": "4", "blocked_reason": 5,
        })),
        vec![
            "\"goal_id\" must be a string",
            "\"revision\" must be a number",
            "\"action\" must be one of [\"edit\",\"pause\",\"resume\",\"complete\",\"blocked\"]",
            "\"objective\" must be a string",
            "\"max_goal_rounds\" must be a number",
            "\"blocked_reason\" must be a string",
        ]
    );
    let negative_zero: Value = dsh_prelude::serde_json::from_str(
        "{\"goal_id\":\"g\",\"revision\":-0,\"action\":\"edit\"}",
    )
    .unwrap();
    assert_eq!(
        validate_update_goal_args(&negative_zero),
        vec!["\"revision\" must be a finite JSON number"]
    );
    assert!(present_update_goal_call(&negative_zero).is_none());
}

#[test]
fn notice_summary_is_bounded_to_javascript_utf16_budget() {
    let input = "x".repeat(121);
    let bounded = bound_context_summary(&input);
    assert_eq!(bounded.encode_utf16().count(), 120);
    assert!(bounded.ends_with('…'));
    assert_eq!(&bounded[..119], &"x".repeat(119));
    assert_eq!(bound_context_summary("short"), "short");
}

#[test]
fn goal_ref_accepts_only_exact_positive_safe_integer_references() {
    assert_eq!(
        goal_ref("goal-1", 1.0).unwrap(),
        GoalRef {
            id: "goal-1".into(),
            revision: 1,
        }
    );
    for (id, revision) in [
        ("", 1.0),
        (" goal-1", 1.0),
        ("goal-1 ", 1.0),
        ("goal-1", 0.0),
        ("goal-1", 1.5),
    ] {
        let err = goal_ref(id, revision).unwrap_err();
        assert_eq!(err.code, GOAL_TOOL_INVALID_UPDATE);
        assert_eq!(
            err.message,
            "goal_id must be non-empty and revision must be a positive safe integer"
        );
    }
}

#[test]
fn authority_requires_exact_live_running_initiator_open_turn_and_root_human_input() {
    let host = MemoryHost::new(Some(0), None);
    let agent = user_agent();
    let mut exec = ToolRunContext::new(Some(agent));
    let execution = goal_tool_execution(&host, &exec).unwrap();
    assert!(direct_human_input_for_test(&host, &execution));
    require_direct_human(&host, &execution).unwrap();

    let no_agent = ToolRunContext::new(None);
    assert_eq!(
        goal_tool_execution(&host, &no_agent).unwrap_err().code,
        GOAL_TOOL_AGENT_REQUIRED
    );

    *host.open_turn_start_seq.lock().unwrap() = None;
    assert_eq!(
        goal_tool_execution(&host, &exec).unwrap_err().code,
        GOAL_TOOL_DRIVER_REQUIRED
    );
    *host.open_turn_start_seq.lock().unwrap() = Some(0);

    let mut nonhuman = user_agent();
    nonhuman.events = Arc::new(user_events(json!({ "kind": "test" })));
    exec.agent = Some(nonhuman);
    let execution = goal_tool_execution(&host, &exec).unwrap();
    assert_eq!(
        require_direct_human(&host, &execution).unwrap_err().code,
        GOAL_TOOL_AUTHORITY_REQUIRED
    );

    let mut child = user_agent();
    child.session_origin = Some(SessionOrigin::Subagent);
    exec.agent = Some(child);
    let execution = goal_tool_execution(&host, &exec).unwrap();
    assert!(!direct_human_input_for_test(&host, &execution));

    let mut stale = user_agent();
    stale.instance_id = "stale".into();
    exec.agent = Some(stale);
    assert_eq!(
        goal_tool_execution(&host, &exec).unwrap_err().code,
        GOAL_TOOL_DRIVER_REQUIRED
    );
}

#[test]
fn completion_authority_prefers_direct_human_then_exact_goal_round() {
    let existing = goal(
        "goal-1",
        1,
        "round-owned",
        GoalPhase::Active,
        1,
        GoalActivation::Armed,
    );
    let host = MemoryHost::new(Some(0), Some(existing.clone()));

    let direct = user_agent();
    let exec = ToolRunContext::new(Some(direct));
    let execution = goal_tool_execution(&host, &exec).unwrap();
    assert_eq!(
        completion_authority(&host, &execution).unwrap(),
        GoalToolAuthority::DirectHuman
    );

    let round_agent = goal_round_agent(&existing);
    let exec = ToolRunContext::new(Some(round_agent));
    let execution = goal_tool_execution(&host, &exec).unwrap();
    assert!(matching_goal_round_for_test(&execution, &existing));
    assert_eq!(
        completion_authority(&host, &execution).unwrap(),
        GoalToolAuthority::GoalRound {
            goal: existing.clone(),
        }
    );

    let mut wrong_round = existing.clone();
    wrong_round.rounds_started = 2;
    assert!(!matching_goal_round_for_test(&execution, &wrong_round));
}

#[test]
fn dispatcher_creates_reads_edits_and_pauses_under_direct_human_authority() {
    let host = Arc::new(MemoryHost::new(Some(0), None));
    let dispatcher = runtime(host.clone());
    let mut exec = ToolRunContext::new(Some(user_agent()));

    block_on(async {
        let empty = dispatcher.execute_get(&mut exec).await.unwrap();
        assert_eq!(empty.value, goal_value(None));

        let created = dispatcher
            .execute_create(
                &CreateGoalArgs {
                    objective: "old".into(),
                    max_goal_rounds: Some(9.0),
                },
                &mut exec,
            )
            .await
            .unwrap();
        let created_goal = created.value.goal().unwrap();
        assert_eq!(created_goal.objective, "old");
        assert_eq!(created_goal.max_goal_rounds, 9);
        assert_eq!(created.value.activation(), Some(GoalActivation::Armed));

        let current = host.goal.lock().unwrap().clone().unwrap();
        let mut edit = update_args(&current, UpdateAction::Edit);
        edit.objective = Some("new".into());
        edit.max_goal_rounds = Some(8.0);
        let edited = dispatcher.execute_update(&edit, &mut exec).await.unwrap();
        let edited_goal = edited.value.goal().unwrap();
        assert_eq!(edited_goal.objective, "new");
        assert_eq!(edited_goal.revision, 2);
        assert_eq!(edited_goal.max_goal_rounds, 8);

        let current = host.goal.lock().unwrap().clone().unwrap();
        let paused = dispatcher
            .execute_update(&update_args(&current, UpdateAction::Pause), &mut exec)
            .await
            .unwrap();
        assert_eq!(paused.value.goal().unwrap().phase, GoalPhase::Paused);
        assert!(paused.additional_contexts.is_empty());

        let current = host.goal.lock().unwrap().clone().unwrap();
        let err = dispatcher
            .execute_update(&update_args(&current, UpdateAction::Resume), &mut exec)
            .await
            .unwrap_err();
        assert_eq!(err.code, GOAL_TOOL_RESUME_PAUSED);
        assert_eq!(
            err.message,
            "the model cannot resume a paused goal; the user must resume it"
        );
    });
}

#[test]
fn dispatcher_enforces_validation_order_and_empty_filler_semantics() {
    let initial = goal(
        "goal-1",
        1,
        "valid",
        GoalPhase::Active,
        0,
        GoalActivation::Armed,
    );
    let host = Arc::new(MemoryHost::new(Some(0), Some(initial.clone())));
    let dispatcher = runtime(host.clone());
    let mut exec = ToolRunContext::new(Some(user_agent()));

    block_on(async {
        let mut blocked = update_args(&initial, UpdateAction::Blocked);
        let err = dispatcher
            .execute_update(&blocked, &mut exec)
            .await
            .unwrap_err();
        assert_eq!(err.code, GOAL_TOOL_INVALID_UPDATE);
        assert_eq!(
            err.message,
            "blocked_reason is required with action blocked"
        );
        blocked.blocked_reason = Some(" ".into());
        assert_eq!(
            dispatcher
                .execute_update(&blocked, &mut exec)
                .await
                .unwrap_err()
                .code,
            GOAL_TOOL_INVALID_UPDATE
        );

        let mut malformed = update_args(&initial, UpdateAction::Edit);
        malformed.goal_id.clear();
        malformed.revision = 0.0;
        malformed.objective = Some("x".into());
        assert_eq!(
            dispatcher
                .execute_update(&malformed, &mut exec)
                .await
                .unwrap_err()
                .code,
            GOAL_TOOL_INVALID_UPDATE
        );

        let mut edit = update_args(&initial, UpdateAction::Edit);
        edit.objective = Some(" ".into());
        assert_eq!(
            dispatcher
                .execute_update(&edit, &mut exec)
                .await
                .unwrap_err()
                .code,
            "GOAL_INVALID_OBJECTIVE"
        );
        assert_eq!(
            host.edits.lock().unwrap().last().unwrap().objective,
            Some(" ".into())
        );

        let mut filler = update_args(&initial, UpdateAction::Edit);
        filler.objective = Some(String::new());
        filler.max_goal_rounds = Some(0.0);
        filler.blocked_reason = Some(String::new());
        assert_eq!(
            dispatcher
                .execute_update(&filler, &mut exec)
                .await
                .unwrap_err()
                .code,
            "GOAL_INVALID_EDIT"
        );
        assert_eq!(
            host.edits.lock().unwrap().last().unwrap(),
            &EditGoalRequest {
                objective: None,
                max_goal_rounds: None,
            }
        );
    });
}

#[test]
fn autonomous_completion_defers_exact_wrapup_context_after_success() {
    let existing = goal(
        "goal-1",
        1,
        "pause cleanly",
        GoalPhase::Active,
        1,
        GoalActivation::Armed,
    );
    let host = Arc::new(MemoryHost::new(Some(0), Some(existing.clone())));
    let dispatcher = runtime(host);
    let mut exec = ToolRunContext::new(Some(goal_round_agent(&existing)));

    block_on(async {
        let result = dispatcher
            .execute_update(&update_args(&existing, UpdateAction::Complete), &mut exec)
            .await
            .unwrap();
        assert_eq!(result.value.goal().unwrap().phase, GoalPhase::Complete);
        assert_eq!(result.additional_contexts.len(), 1);
        let context = &result.additional_contexts[0];
        assert_eq!(context.role, "user");
        assert_eq!(context.source.kind, "tool-goal");
        assert_eq!(
            context.source.fields.get("form"),
            Some(&Value::String("notice".into()))
        );
        assert_eq!(
            context.source.fields.get("summary"),
            Some(&Value::String("complete: pause cleanly".into()))
        );
        let ContentBlock::Text { text } = &context.content[0];
        assert!(text.contains("<goal_complete>"));
        assert!(text.contains("\"pause cleanly\""));
        assert!(text.contains(
            "Do not call any more tools in this run; further work waits for the user's next instruction."
        ));
    });
}

#[test]
fn direct_human_completion_does_not_defer_wrapup_context() {
    let existing = goal(
        "goal-1",
        1,
        "finish now",
        GoalPhase::Active,
        0,
        GoalActivation::Armed,
    );
    let host = Arc::new(MemoryHost::new(Some(0), Some(existing.clone())));
    let dispatcher = runtime(host);
    let mut exec = ToolRunContext::new(Some(user_agent()));

    block_on(async {
        let result = dispatcher
            .execute_update(&update_args(&existing, UpdateAction::Complete), &mut exec)
            .await
            .unwrap();
        assert!(result.additional_contexts.is_empty());
    });
}

#[test]
fn autonomous_block_threshold_is_hard_and_success_defers_blocked_context() {
    let existing = goal(
        "goal-1",
        1,
        "blocked eventually",
        GoalPhase::Active,
        2,
        GoalActivation::Armed,
    );
    let host = Arc::new(MemoryHost::new(Some(0), Some(existing.clone())));
    let dispatcher = runtime(host.clone());
    let mut args = update_args(&existing, UpdateAction::Blocked);
    args.blocked_reason = Some("The required credential is still unavailable.".into());
    let mut exec = ToolRunContext::new(Some(goal_round_agent(&existing)));

    block_on(async {
        let err = dispatcher
            .execute_update(&args, &mut exec)
            .await
            .unwrap_err();
        assert_eq!(err.code, GOAL_TOOL_BLOCK_THRESHOLD);
        assert_eq!(
            err.message,
            "blocked requires at least 3 consecutive goal rounds; current round is 2"
        );

        let mut third = existing.clone();
        third.rounds_started = 3;
        *host.goal.lock().unwrap() = Some(third.clone());
        let mut exec = ToolRunContext::new(Some(goal_round_agent(&third)));
        args.revision = third.revision as f64;
        let result = dispatcher.execute_update(&args, &mut exec).await.unwrap();
        let blocked_goal = result.value.goal().unwrap();
        assert_eq!(blocked_goal.phase, GoalPhase::Blocked);
        assert_eq!(
            blocked_goal.blocked_reason,
            Some(GoalBlockReason {
                code: "model-reported".into(),
                message: "The required credential is still unavailable.".into(),
            })
        );
        assert_eq!(result.additional_contexts.len(), 1);
        let ContentBlock::Text { text } = &result.additional_contexts[0].content[0];
        assert!(text.contains("<goal_blocked>"));
        assert!(text.contains("The required credential is still unavailable."));
    });
}

#[test]
fn plugin_apply_validates_before_exposing_contributions() {
    let host: Arc<dyn GoalToolHost> = Arc::new(MemoryHost::new(Some(0), None));
    assert!(
        apply(
            host.clone(),
            Config {
                blocked_after_consecutive_rounds: Some(1.5),
            },
        )
        .is_err()
    );
    let plugin = apply(host, Config::default()).unwrap();
    assert_eq!(plugin.system_prompt_section().order, 2400);
    assert_eq!(plugin.tool_specs().len(), 3);
    assert_eq!(plugin.tool_specs()[0].name, "get_goal");
    assert_eq!(plugin.tool_specs()[1].name, "create_goal");
    assert_eq!(plugin.tool_specs()[2].name, "update_goal");
    assert!(
        plugin
            .tool_specs()
            .iter()
            .all(|spec| spec.execution_mode == "exclusive")
    );
}
