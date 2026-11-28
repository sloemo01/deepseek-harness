//! Behavior tests for the plan-mode migration unit.

use dsh_prelude::{anyhow::anyhow, futures::executor::block_on};
use serde_json::json;

use super::*;

fn command_run(id: &str, args: Option<&str>) -> PlanProjectionEvent {
    PlanProjectionEvent::CommandRun {
        command_id: CommandId::new(id),
        name: "plan".to_owned(),
        args: args.map(str::to_owned),
    }
}

fn command_done(id: &str, success: bool) -> PlanProjectionEvent {
    PlanProjectionEvent::CommandDone {
        command_id: CommandId::new(id),
        settlement: if success {
            CommandSettlement::Success
        } else {
            CommandSettlement::ErrorOrOther
        },
    }
}

fn mode(active: bool) -> PlanProjectionEvent {
    PlanProjectionEvent::PlanMode { active }
}

#[test]
fn projection_empty_pending_success_error_and_entered() {
    let mut state = plan_unit_initial_state();
    assert_eq!(
        plan_projection_view(&state),
        PlanProjection {
            active: false,
            pending: false
        }
    );

    state = apply_plan_projection(&state, &command_run("one", Some("")));
    assert_eq!(
        plan_projection_view(&state),
        PlanProjection {
            active: false,
            pending: true
        }
    );
    state = apply_plan_projection(&state, &command_done("one", true));
    assert!(plan_projection_view(&state).pending);
    state = apply_plan_projection(&state, &mode(true));
    assert_eq!(
        plan_projection_view(&state),
        PlanProjection {
            active: true,
            pending: false
        }
    );
    assert!(state.entered);

    state = apply_plan_projection(&state, &command_run("off", Some(" off")));
    assert!(plan_projection_view(&state).pending);
    state = apply_plan_projection(&state, &command_done("off", false));
    assert_eq!(
        plan_projection_view(&state),
        PlanProjection {
            active: true,
            pending: false
        }
    );

    state = apply_plan_projection(&state, &mode(false));
    assert!(!state.active);
    assert!(state.entered, "entered is sticky after leaving plan mode");
}

#[test]
fn projection_ignores_no_input_and_other_commands_and_nets_out_matching_selection() {
    let mut state = plan_unit_initial_state();
    state = apply_plan_projection(&state, &mode(true));
    state = apply_plan_projection(
        &state,
        &PlanProjectionEvent::CommandRun {
            command_id: CommandId::new("other"),
            name: "compact".to_owned(),
            args: Some(String::new()),
        },
    );
    assert_eq!(
        plan_projection_view(&state),
        PlanProjection {
            active: true,
            pending: false
        }
    );

    state = apply_plan_projection(&state, &command_run("no-input", None));
    assert_eq!(state.running, None);

    state = apply_plan_projection(&state, &mode(false));
    state = apply_plan_projection(&state, &command_run("same", Some("off")));
    state = apply_plan_projection(&state, &command_done("same", true));
    assert_eq!(
        plan_projection_view(&state),
        PlanProjection {
            active: false,
            pending: false
        }
    );
}

#[test]
fn decode_projection_event_reads_session_wire_payloads() {
    let event = decode_projection_event(
        "command/run",
        &json!({
            "commandId":"cmd-1",
            "name":"plan",
            "args":" off",
            "source":{"kind":"user"}
        }),
    )
    .unwrap();
    assert_eq!(event, command_run("cmd-1", Some(" off")));

    let event = decode_projection_event("plan/mode", &json!({"active":true})).unwrap();
    assert_eq!(event, mode(true));
    assert_eq!(
        decode_projection_event("step/start", &json!({"turn":1})).unwrap(),
        PlanProjectionEvent::Other
    );
}

#[test]
fn fold_plan_mode_takes_last_value_and_prefix_end() {
    let events = [mode(true), mode(false), mode(true)];
    assert!(fold_plan_mode(&events, None));
    assert!(!fold_plan_mode(&events, Some(2)));
    assert!(fold_plan_mode(&events, Some(1)));
    assert!(!fold_plan_mode(&events, Some(0)));
}

#[test]
fn projection_state_wire_requires_nullable_keys_and_rejects_unknown_keys() {
    let value = json!({"active":false,"wanted":null,"running":null,"entered":false});
    assert_eq!(
        parse_plan_unit_state(&value).unwrap(),
        plan_unit_initial_state()
    );
    assert!(parse_plan_unit_state(&json!({"active":false,"entered":false})).is_err());
    assert!(
        parse_plan_unit_state(&json!({
            "active":false,
            "wanted":null,
            "running":null,
            "entered":false,
            "extra":true
        }))
        .is_err()
    );
    assert_eq!(
        parse_plan_projection(&json!({"active":false,"pending":false})).unwrap(),
        PlanProjection {
            active: false,
            pending: false
        }
    );
    assert!(parse_plan_projection(&json!({"active":false,"pending":false,"x":1})).is_err());
}

#[test]
fn config_validation_exact_errors() {
    assert_eq!(
        resolve_config_value(&json!({})).unwrap_err(),
        "PlanModeConfig needs a string `section`"
    );
    assert_eq!(
        resolve_config_value(&json!({"section":5})).unwrap_err(),
        "PlanModeConfig needs a string `section`"
    );
    assert_eq!(
        resolve_config_value(&json!({"section":"   "})).unwrap_err(),
        "PlanModeConfig needs a non-empty `section`"
    );
    assert_eq!(
        resolve_config_value(&json!({"section":"x","tools":["read"]})).unwrap_err(),
        "PlanModeConfig has unknown key(s) tools — config is { section }"
    );
    assert_eq!(
        resolve_config_value(&json!({"section":"x"})).unwrap(),
        PlanModeConfig {
            section: "x".to_owned()
        }
    );
}

struct MockSession {
    key: PlanSessionKey,
    state: PlanUnitState,
    open_turn: bool,
    fail_appends: bool,
    appended_modes: Vec<bool>,
    injected: Vec<PlanUserMessage>,
    steered: Vec<PlanUserMessage>,
}

impl MockSession {
    fn new(active: bool, open_turn: bool) -> Self {
        Self {
            key: PlanSessionKey::new("session-1"),
            state: PlanUnitState {
                active,
                wanted: None,
                running: None,
                entered: active,
            },
            open_turn,
            fail_appends: false,
            appended_modes: Vec::new(),
            injected: Vec::new(),
            steered: Vec::new(),
        }
    }
}

impl controller::PlanSessionFacade for MockSession {
    fn session_key(&self) -> PlanSessionKey {
        self.key.clone()
    }

    fn plan_projection_state(&self) -> dsh_prelude::anyhow::Result<PlanUnitState> {
        Ok(self.state.clone())
    }

    fn has_open_turn(&self) -> bool {
        self.open_turn
    }

    fn append_plan_mode(&mut self, active: bool) -> dsh_prelude::anyhow::Result<()> {
        if self.fail_appends {
            return Err(anyhow!("backend gone"));
        }
        self.state.active = active;
        self.state.entered |= active;
        self.appended_modes.push(active);
        Ok(())
    }

    fn inject_user_message(&mut self, message: PlanUserMessage) -> dsh_prelude::anyhow::Result<()> {
        self.injected.push(message);
        Ok(())
    }

    fn steer_user_message(&mut self, message: PlanUserMessage) -> dsh_prelude::anyhow::Result<()> {
        self.steered.push(message);
        Ok(())
    }
}

fn controller() -> PlanModeController {
    let mut controller = PlanModeController::new(PlanModeConfig {
        section: "plan policy".to_owned(),
    })
    .unwrap();
    controller.mark_projection_ready();
    controller
}

#[test]
fn set_commits_between_turns_and_narrates_every_transition() {
    let mut controller = controller();
    let mut session = MockSession::new(false, false);
    assert_eq!(
        controller.set(&mut session, true).unwrap(),
        PlanModeSetOutcome::Committed
    );
    assert_eq!(
        controller.set(&mut session, false).unwrap(),
        PlanModeSetOutcome::Committed
    );
    assert_eq!(session.appended_modes, vec![true, false]);
    assert_eq!(session.injected[0].role, "user");
    assert_eq!(session.injected[0].id.as_str().len(), 36);
    assert_eq!(
        serde_json::to_value(&session.injected[0].source).unwrap(),
        json!({
            "kind":"plan-mode",
            "form":"notice",
            "summary":"The user switched this session to plan mode."
        })
    );
    let notices = session
        .injected
        .iter()
        .filter_map(|message| message.content[0].as_text())
        .collect::<Vec<_>>();
    assert_eq!(
        notices,
        vec![
            "The user switched this session to plan mode.",
            "The user switched this session back to the default mode."
        ]
    );
}

#[test]
fn open_turn_selection_queues_and_boundary_commits_once() {
    let mut controller = controller();
    let mut session = MockSession::new(false, true);
    assert_eq!(
        controller.set(&mut session, true).unwrap(),
        PlanModeSetOutcome::Queued
    );
    assert_eq!(
        controller.get(&session).unwrap(),
        PlanModeGet {
            active: false,
            pending: Some(true)
        }
    );
    let notice = controller.on_boundary(&mut session).unwrap().unwrap();
    assert_eq!(
        notice.content[0].as_text(),
        Some("The user switched this session to plan mode.")
    );
    assert!(session.state.active);
    assert!(controller.on_boundary(&mut session).unwrap().is_none());
    assert_eq!(session.appended_modes, vec![true]);
}

#[test]
fn boundary_nets_out_return_to_logged_state_and_append_failure_stays_pending() {
    let mut controller = controller();
    let mut session = MockSession::new(false, true);
    controller.set(&mut session, true).unwrap();
    assert_eq!(
        controller.set(&mut session, false).unwrap(),
        PlanModeSetOutcome::Cancelled
    );
    assert!(controller.on_boundary(&mut session).unwrap().is_none());
    assert!(session.appended_modes.is_empty());

    controller.set(&mut session, true).unwrap();
    session.fail_appends = true;
    assert!(controller.on_boundary(&mut session).is_err());
    assert_eq!(
        controller.get(&session).unwrap(),
        PlanModeGet {
            active: false,
            pending: Some(true)
        }
    );
    session.fail_appends = false;
    assert!(controller.on_boundary(&mut session).unwrap().is_some());
    assert!(session.state.active);
}

#[test]
fn prompt_sections_follow_entered_and_selected_state() {
    let mut controller = controller();
    let mut session = MockSession::new(false, true);
    assert_eq!(controller.policy_text(Some(&session)).unwrap(), "");
    assert_eq!(controller.status_text(Some(&session)).unwrap(), "");
    controller.set(&mut session, true).unwrap();
    assert_eq!(
        controller.policy_text(Some(&session)).unwrap(),
        "The following instructions apply only while plan mode is active.\n\nplan policy"
    );
    assert_eq!(
        controller.status_text(Some(&session)).unwrap(),
        "Plan mode is active. Follow the plan-mode instructions."
    );
    assert!(controller.exit_tool_admitted(&session).unwrap());
}

#[test]
fn plan_command_copy_and_steering_match_oracle() {
    let mut controller = controller();
    let mut session = MockSession::new(false, false);
    let result = controller
        .handle_plan_command(&mut session, " sketch it", vec![json!({"type":"image"})])
        .unwrap();
    assert_eq!(
        result,
        PlanCommandResult::Success {
            text: "Plan mode on. Use /plan off to leave.".to_owned()
        }
    );
    assert_eq!(session.steered.len(), 1);
    assert_eq!(session.steered[0].content.len(), 2);
    assert_eq!(session.steered[0].content[1].as_text(), Some("sketch it"));

    let result = controller
        .handle_plan_command(&mut session, "off", vec![json!({"type":"image"})])
        .unwrap();
    assert_eq!(
        result,
        PlanCommandResult::Error {
            text: "Attachments cannot accompany /plan off.".to_owned()
        }
    );
}

struct StaticReview {
    answers: PlanReviewAnswers,
    last_request: std::sync::Mutex<Option<PlanReviewRequest>>,
}

#[dsh_prelude::async_trait]
impl PlanReviewChannel for StaticReview {
    async fn ask_plan_review(
        &self,
        request: PlanReviewRequest,
    ) -> Result<PlanReviewAnswers, UserQuestionFailure> {
        *self.last_request.lock().unwrap() = Some(request);
        Ok(self.answers.clone())
    }
}

struct CancelReview;

#[dsh_prelude::async_trait]
impl PlanReviewChannel for CancelReview {
    async fn ask_plan_review(
        &self,
        _request: PlanReviewRequest,
    ) -> Result<PlanReviewAnswers, UserQuestionFailure> {
        Err(UserQuestionFailure::Cancelled)
    }
}

#[derive(Default)]
struct MockConcluder {
    concluded: bool,
}

impl TurnConcluder for MockConcluder {
    fn conclude_turn(&mut self) {
        self.concluded = true;
    }
}

fn review_answer(selected: &[&str], custom: Option<&str>) -> PlanReviewAnswers {
    PlanReviewAnswers {
        answers: vec![PlanReviewAnswerEntry {
            id: REVIEW_ID.to_owned(),
            selected: selected.iter().map(|label| label.to_string()).collect(),
            custom: custom.map(str::to_owned),
        }],
    }
}

#[test]
fn exit_plan_mode_approval_queues_silent_exit_and_declares_review_intent() {
    let mut controller = controller();
    let mut session = MockSession::new(true, true);
    let channel = StaticReview {
        answers: review_answer(&[APPROVE_LABEL], None),
        last_request: std::sync::Mutex::new(None),
    };
    let mut concluder = MockConcluder::default();
    let result = block_on(controller.execute_exit_plan_mode(
        Some(&mut session),
        &ExitPlanModeArgs {
            plan: "# The plan\n\ndo things".to_owned(),
        },
        Some(&channel),
        "call-exit-1",
        &mut concluder,
    ))
    .unwrap();
    assert_eq!(
        result,
        ExitPlanModeResult {
            approved: true,
            concluded_turn: false
        }
    );
    assert_eq!(
        controller.get(&session).unwrap(),
        PlanModeGet {
            active: true,
            pending: Some(false)
        }
    );
    let request = channel.last_request.lock().unwrap().clone().unwrap();
    assert_eq!(
        request.questions[0].intent,
        json!({"kind":"plan-review","approve":"Approve","callId":"call-exit-1"})
    );

    let notice = controller.on_boundary(&mut session).unwrap();
    assert!(notice.is_none(), "the tool result is already the narration");
    assert!(!session.state.active);
}

#[test]
fn exit_plan_mode_revision_feedback_and_validation_are_exact() {
    let mut controller = controller();
    let mut session = MockSession::new(true, true);
    let channel = StaticReview {
        answers: review_answer(&[KEEP_PLANNING_LABEL], Some("consider the resume path")),
        last_request: std::sync::Mutex::new(None),
    };
    let mut concluder = MockConcluder::default();
    let error = block_on(controller.execute_exit_plan_mode(
        Some(&mut session),
        &ExitPlanModeArgs {
            plan: "# The plan".to_owned(),
        },
        Some(&channel),
        "call-exit-2",
        &mut concluder,
    ))
    .unwrap_err();
    let ExitPlanModeFailure::PlanMode(error) = error else {
        panic!("expected typed plan-mode failure")
    };
    assert_eq!(error.code(), PlanModeErrorCode::RevisionRequested);
    assert_eq!(
        error.to_string(),
        "The user chose to keep planning; their feedback: consider the resume path"
    );

    let error = validate_exit_plan_args(&ExitPlanModeArgs {
        plan: "heading-less".to_owned(),
    })
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "exit_plan_mode requires a non-empty markdown plan starting with a # heading"
    );
}

#[test]
fn agentless_exit_call_is_context_unavailable_before_state_or_args() {
    let mut controller = controller();
    let mut concluder = MockConcluder::default();
    let error = block_on(controller.execute_exit_plan_mode(
        None,
        &ExitPlanModeArgs {
            plan: String::new(),
        },
        None,
        "call-exit-agentless",
        &mut concluder,
    ))
    .unwrap_err();
    assert_eq!(error.error_name(), "ToolContextUnavailableError");
    assert_eq!(
        error.error_code().as_deref(),
        Some("TOOL_CONTEXT_UNAVAILABLE")
    );
    assert_eq!(error.to_string(), "exit_plan_mode requires a calling agent");
}

#[test]
fn dismissed_review_concludes_turn_as_success() {
    let mut controller = controller();
    let mut session = MockSession::new(true, true);
    let mut concluder = MockConcluder::default();
    let result = block_on(controller.execute_exit_plan_mode(
        Some(&mut session),
        &ExitPlanModeArgs {
            plan: "# P".to_owned(),
        },
        Some(&CancelReview),
        "call-exit-3",
        &mut concluder,
    ))
    .unwrap();
    assert_eq!(
        result,
        ExitPlanModeResult {
            approved: false,
            concluded_turn: true
        }
    );
    assert!(concluder.concluded);
    assert!(session.state.active);
}

#[test]
fn headings_schemas_and_presentation_match_oracle() {
    assert_eq!(
        first_heading("intro\n## Fix the flake   \nsteps"),
        Some("Fix the flake".to_owned())
    );
    assert_eq!(first_heading("no heading"), None);
    assert!(valid_exit_plan_markdown("  # P"));
    assert!(!valid_exit_plan_markdown("#"));
    assert!(!valid_exit_plan_markdown("#   "));

    let presentation = present_exit_plan_mode_call(&ExitPlanModeArgs {
        plan: "## Fix the flake\n\nsteps".to_owned(),
    });
    assert_eq!(presentation.card, "generic");
    assert_eq!(presentation.title, "Fix the flake");
    assert_eq!(presentation.kind, "other");
    assert_eq!(
        presentation.content[0].as_text(),
        Some("## Fix the flake\n\nsteps")
    );
    assert_eq!(
        exit_plan_mode_output_schema(),
        json!({
            "type":"object",
            "additionalProperties":false,
            "properties":{"approved":{"type":"boolean","required":true}}
        })
    );
}

#[test]
fn projection_unavailable_is_typed_until_activation() {
    let controller = PlanModeController::new(PlanModeConfig {
        section: "plan policy".to_owned(),
    })
    .unwrap();
    let session = MockSession::new(false, false);
    let error = controller.get(&session).unwrap_err();
    let plan_error = error.downcast_ref::<PlanModeError>().unwrap();
    assert_eq!(plan_error.code(), PlanModeErrorCode::StateUnavailable);
    assert_eq!(
        plan_error.to_string(),
        "plan mode is not ready; await plugin activation before running an agent"
    );
}

#[test]
fn prompt_sections_register_through_real_loader_composition() {
    use std::sync::{Arc, Mutex};

    use dsh_cordis::{Context, Plugin, Runtime};
    use dsh_core_system_prompt::units::u042a::{SystemPrompt, render_prompt};
    use dsh_prelude::async_trait;
    use dsh_prelude::futures::executor::block_on;

    struct Provider(SystemPrompt);

    #[async_trait]
    impl Plugin for Provider {
        fn name(&self) -> &'static str {
            "system-prompt"
        }

        async fn apply(&self, ctx: &Context) -> dsh_prelude::anyhow::Result<()> {
            ctx.provide("systemPrompt", Arc::new(self.0.clone()))?;
            Ok(())
        }
    }

    struct PlanSections {
        controller: Arc<Mutex<PlanModeController>>,
        session_active: bool,
    }

    #[async_trait]
    impl Plugin for PlanSections {
        fn name(&self) -> &'static str {
            "plan-mode"
        }

        async fn apply(&self, ctx: &Context) -> dsh_prelude::anyhow::Result<()> {
            let service = ctx.get::<SystemPrompt>("systemPrompt").unwrap();
            let active = self.session_active;
            let policy_controller = self.controller.clone();
            let status_controller = self.controller.clone();
            crate::units::u032b::register_prompt_sections(
                ctx,
                &service,
                None,
                Arc::new(move |_assembly| {
                    let controller = policy_controller.lock().unwrap();
                    if active {
                        Ok(format!(
                            "The following instructions apply only while plan mode is active.\n\n{}",
                            controller.section()
                        ))
                    } else {
                        Ok(String::new())
                    }
                }),
                Arc::new(move |_assembly| {
                    drop(status_controller.lock().unwrap());
                    Ok(if active {
                        "Plan mode is active. Follow the plan-mode instructions.".to_owned()
                    } else {
                        String::new()
                    })
                }),
            )
        }
    }

    block_on(async {
        let service = SystemPrompt::new();
        let mut runtime = Runtime::new();
        runtime
            .mount(&Provider(service.clone()))
            .await
            .unwrap();
        let mut controller = PlanModeController::new(PlanModeConfig {
            section: "plan policy".to_owned(),
        })
        .unwrap();
        controller.mark_projection_ready();
        runtime
            .mount(&PlanSections {
                controller: Arc::new(Mutex::new(controller)),
                session_active: true,
            })
            .await
            .unwrap();

        let assembly = service.assemble(None).unwrap();
        assert_eq!(assembly.sections.len(), 2);
        assert_eq!(assembly.sections[0].name, "plan:policy");
        assert_eq!(assembly.sections[0].order, 500);
        assert_eq!(assembly.sections[1].name, "plan:status");
        assert_eq!(assembly.sections[1].order, 501);
        assert_eq!(
            render_prompt(&assembly).unwrap(),
            "The following instructions apply only while plan mode is active.\n\nplan policy\n\nPlan mode is active. Follow the plan-mode instructions."
        );

        // Unloading retires the controller's sections through ordinary disposal.
        runtime.shutdown().await;
        assert!(service.assemble(None).unwrap().sections.is_empty());
    });
}

#[test]
fn prompt_section_specs_use_owner_table_placement() {
    let [policy, status] = crate::units::u032b::prompt_section_specs();
    assert_eq!(policy.order, 500);
    assert_eq!(status.order, 501);
    assert_eq!(policy.name, "plan:policy");
    assert_eq!(status.name, "plan:status");
    assert_eq!(status.replacement, Some(""));
}
