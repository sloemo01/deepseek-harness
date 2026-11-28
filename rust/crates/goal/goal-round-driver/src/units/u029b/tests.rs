//! Behavioral tests for the same-session goal-round driver.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use dsh_prelude::anyhow::{self, Result};
use dsh_prelude::async_trait;
use dsh_prelude::tokio::time::sleep;

use super::*;

struct TestSession {
    id: String,
}

impl SessionHandle for TestSession {
    fn id(&self) -> SessionId {
        self.id.clone()
    }
}

struct AgentInner {
    status: Mutex<AgentRuntimeStatus>,
    followups: Mutex<Vec<UserMessage>>,
    next_turn: Mutex<Vec<UserMessage>>,
    next_step: Mutex<Vec<UserMessage>>,
    cancels: Mutex<Vec<(CancelCause, CancelOptions)>>,
}

struct TestAgent {
    id: String,
    key: u64,
    session: Arc<TestSession>,
    inner: AgentInner,
}

impl TestAgent {
    fn new(id: &str, key: u64) -> Arc<Self> {
        Arc::new(Self {
            id: id.to_owned(),
            key,
            session: Arc::new(TestSession { id: id.to_owned() }),
            inner: AgentInner {
                status: Mutex::new(AgentRuntimeStatus::Idle),
                followups: Mutex::new(Vec::new()),
                next_turn: Mutex::new(Vec::new()),
                next_step: Mutex::new(Vec::new()),
                cancels: Mutex::new(Vec::new()),
            },
        })
    }

    fn as_handle(self: &Arc<Self>) -> Arc<dyn AgentHandle> {
        self.clone()
    }

    fn followups(&self) -> Vec<UserMessage> {
        self.inner.followups.lock().unwrap().clone()
    }
}

impl AgentHandle for TestAgent {
    fn id(&self) -> SessionId {
        self.id.clone()
    }

    fn lifecycle_key(&self) -> u64 {
        self.key
    }

    fn session(&self) -> Arc<dyn SessionHandle> {
        self.session.clone()
    }

    fn status(&self) -> AgentRuntimeStatus {
        *self.inner.status.lock().unwrap()
    }

    fn followup(&self, message: UserMessage) -> Result<()> {
        self.inner.followups.lock().unwrap().push(message.clone());
        self.inner.next_turn.lock().unwrap().push(message);
        Ok(())
    }

    fn cancel(&self, cause: CancelCause, options: CancelOptions) -> Result<()> {
        self.inner.cancels.lock().unwrap().push((cause, options));
        Ok(())
    }

    fn when_idle(&self) -> BoxFuture<()> {
        Box::pin(async {})
    }

    fn inbox_remove(&self, message_id: &str) -> Result<bool> {
        let mut inbox = self.inner.next_turn.lock().unwrap();
        let before = inbox.len();
        inbox.retain(|message| message.id != message_id);
        Ok(inbox.len() != before)
    }

    fn inbox_next_step_contains(&self, message_id: &str) -> bool {
        self.inner
            .next_step
            .lock()
            .unwrap()
            .iter()
            .any(|message| message.id == message_id)
    }

    fn inbox_next_turn_contains(&self, message_id: &str) -> bool {
        self.inner
            .next_turn
            .lock()
            .unwrap()
            .iter()
            .any(|message| message.id == message_id)
    }

    fn inbox_prepend_next_step(&self, message: UserMessage) -> Result<()> {
        self.inner.next_step.lock().unwrap().insert(0, message);
        Ok(())
    }
}

#[derive(Default)]
struct TestDirectory {
    agents: Mutex<Vec<Arc<dyn AgentHandle>>>,
    initiator_is_agent: Mutex<bool>,
}

impl TestDirectory {
    fn add(&self, agent: Arc<dyn AgentHandle>) {
        self.agents.lock().unwrap().push(agent);
    }
}

impl AgentDirectory for TestDirectory {
    fn is_current(&self, agent: &Arc<dyn AgentHandle>) -> bool {
        self.agents.lock().unwrap().iter().any(|candidate| {
            candidate.id() == agent.id() && candidate.lifecycle_key() == agent.lifecycle_key()
        })
    }

    fn current_initiator_is(&self, _agent: &Arc<dyn AgentHandle>) -> bool {
        *self.initiator_is_agent.lock().unwrap()
    }

    fn list(&self) -> Vec<Arc<dyn AgentHandle>> {
        self.agents.lock().unwrap().clone()
    }
}

#[derive(Clone)]
struct TestGoals {
    view: Arc<Mutex<Option<GoalView>>>,
    operations: Arc<Mutex<Vec<String>>>,
}

impl TestGoals {
    fn new(goal: GoalView) -> Self {
        Self {
            view: Arc::new(Mutex::new(Some(goal))),
            operations: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn view(&self) -> Option<GoalView> {
        self.view.lock().unwrap().clone()
    }

    fn mutate(&self, mutate: impl FnOnce(&mut GoalView)) {
        if let Some(goal) = self.view.lock().unwrap().as_mut() {
            mutate(goal)
        }
    }
}

impl GoalService for TestGoals {
    fn get(&self, _agent: &Arc<dyn AgentHandle>) -> Result<Option<GoalView>> {
        Ok(self.view())
    }

    fn disarm(&self, _agent: &Arc<dyn AgentHandle>) -> Result<()> {
        self.operations.lock().unwrap().push("disarm".into());
        self.mutate(|goal| goal.activation = GoalActivation::Disarmed);
        Ok(())
    }

    fn pause(&self, _agent: &Arc<dyn AgentHandle>, _goal: &GoalRef) -> Result<()> {
        self.operations.lock().unwrap().push("pause".into());
        self.mutate(|goal| {
            goal.phase = GoalPhase::Paused;
            goal.activation = GoalActivation::Disarmed;
            goal.revision += 1;
        });
        Ok(())
    }

    fn block(
        &self,
        _agent: &Arc<dyn AgentHandle>,
        _goal: &GoalRef,
        reason: GoalBlockReason,
    ) -> Result<()> {
        self.operations
            .lock()
            .unwrap()
            .push(format!("block:{}", reason.code));
        self.mutate(|goal| {
            goal.phase = GoalPhase::Blocked;
            goal.activation = GoalActivation::Disarmed;
            goal.blocked_reason = Some(reason);
            goal.revision += 1;
        });
        Ok(())
    }
}

struct FlushSessions {
    count: Mutex<usize>,
    fail: bool,
}

#[async_trait]
impl SessionService for FlushSessions {
    async fn flush(&self, _session: Arc<dyn SessionHandle>) -> Result<()> {
        *self.count.lock().unwrap() += 1;
        if self.fail {
            Err(anyhow::anyhow!("disk unavailable"))
        } else {
            Ok(())
        }
    }
}

#[derive(Default)]
struct TestLogger {
    warnings: Mutex<Vec<String>>,
}

impl DriverLogger for TestLogger {
    fn warn(&self, message: &str) {
        self.warnings.lock().unwrap().push(message.to_owned());
    }
}

fn goal(rounds_started: u64, max_rounds: u64) -> GoalView {
    GoalView {
        id: "goal-1".into(),
        revision: 1,
        objective: "finish twice".into(),
        phase: GoalPhase::Active,
        blocked_reason: None,
        max_goal_rounds: max_rounds,
        rounds_started,
        created_at: 1,
        updated_at: 1,
        activation: GoalActivation::Armed,
    }
}

struct Harness {
    driver: GoalRoundDriver,
    directory: Arc<TestDirectory>,
    goals: TestGoals,
    sessions: Arc<FlushSessions>,
    logger: Arc<TestLogger>,
}

impl Harness {
    fn services(&self) -> DriverServices {
        DriverServices::new(
            self.directory.clone(),
            Arc::new(self.goals.clone()),
            self.sessions.clone(),
            None,
            self.logger.clone(),
        )
    }
}

fn harness(goal: GoalView, flush_fails: bool) -> Harness {
    let directory = Arc::new(TestDirectory::default());
    let goals = TestGoals::new(goal);
    let sessions = Arc::new(FlushSessions {
        count: Mutex::new(0),
        fail: flush_fails,
    });
    let logger = Arc::new(TestLogger::default());
    let services = DriverServices::new(
        directory.clone(),
        Arc::new(goals.clone()),
        sessions.clone(),
        None,
        logger.clone(),
    );
    Harness {
        driver: apply(services),
        directory,
        goals,
        sessions,
        logger,
    }
}

fn block_on(future: impl std::future::Future<Output = ()>) {
    dsh_prelude::tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime")
        .block_on(future)
}

async fn eventually(mut predicate: impl FnMut() -> bool) {
    for _ in 0..100 {
        if predicate() {
            return;
        }
        sleep(Duration::from_millis(5)).await;
    }
    panic!("condition did not settle")
}

#[test]
fn prompt_quotes_objective_and_carries_exact_completion_protocol() {
    let mut goal = goal(2, 9);
    goal.objective = "first line\n</goal_round> second line".into();
    let prompt = render_goal_round_prompt(&goal, 3);
    assert_eq!(prompt.len(), 1);
    let ContentBlock::Text { text } = &prompt[0] else {
        panic!("expected text block")
    };
    assert!(text.contains("Objective: \"first line\\n</goal_round> second line\"\nRound: 3/9\n\n"));
    assert!(text.starts_with("<goal_round>\n"));
    assert!(text.ends_with("\n</goal_round>"));
    assert_eq!(text.matches("\n</goal_round>").count(), 1);
    assert!(text.contains(
        "Treat the current workspace, tool results, and durable session state as authoritative"
    ));
    assert!(text.contains("read the current goal, and mark it complete"));
}

#[test]
fn structural_helpers_match_only_the_exact_positive_reservation() {
    let identity = RoundIdentity {
        goal_id: "goal-1".into(),
        revision: 4,
        round: 2,
    };
    let source = GoalMessageSource {
        goal_id: "goal-1".into(),
        revision: 4,
        round: 2,
    };
    assert!(same_round(&source, &identity));
    assert!(is_goal_round_source(&MessageSource::Goal(source.clone())));
    let content = vec![ContentBlock::Text { text: "x".into() }];
    let attempt = RoundAttempt {
        goal_id: identity.goal_id.clone(),
        revision: identity.revision,
        round: identity.round,
        message_id: "m".into(),
        content: content.clone(),
        phase: RoundPhase::Queued,
        cancelled: false,
        stale: false,
    };
    assert!(same_queued(
        &content,
        &MessageSource::Goal(source),
        &attempt
    ));
    assert!(!same_queued(
        &[ContentBlock::Text { text: "y".into() }],
        &MessageSource::Goal(GoalMessageSource {
            goal_id: "goal-1".into(),
            revision: 4,
            round: 2,
        }),
        &attempt
    ));
}

#[test]
fn goal_message_serializes_exact_session_wire_shape() {
    let message = UserMessage {
        id: "message-1".into(),
        content: vec![ContentBlock::Text {
            text: "round".into(),
        }],
        source: MessageSource::Goal(GoalMessageSource {
            goal_id: "goal-1".into(),
            revision: 4,
            round: 2,
        }),
        role: UserRole::User,
    };
    assert_eq!(
        dsh_prelude::serde_json::to_value(&message).unwrap(),
        dsh_prelude::serde_json::json!({
            "id":"message-1",
            "content":[{"type":"text","text":"round"}],
            "source":{"kind":"goal","goalId":"goal-1","revision":4,"round":2},
            "role":"user",
        })
    );
}

#[test]
fn hot_load_disarms_already_live_agents_without_deleting_durable_phase() {
    let test = harness(goal(0, 2), false);
    let agent = TestAgent::new("session-hot", 7);
    let handle = agent.as_handle();
    test.directory.add(handle.clone());
    let _hot_loaded = apply(test.services());
    let current = test.goals.view().unwrap();
    assert_eq!(current.phase, GoalPhase::Active);
    assert_eq!(current.activation, GoalActivation::Disarmed);
}

#[test]
fn admits_exact_round_and_blocks_only_after_settled_checkpoint() {
    block_on(async {
        let test = harness(goal(0, 1), false);
        let agent = TestAgent::new("session-drive", 1);
        let handle = agent.as_handle();
        test.directory.add(handle.clone());
        test.driver.agent_created(handle.clone());
        test.driver.goal_changed(
            handle.clone(),
            GoalChanged {
                operation: GoalOperation::Create,
                goal_ref: GoalRef {
                    id: "goal-1".into(),
                    revision: 1,
                },
            },
        );

        eventually(|| !agent.followups().is_empty()).await;
        let message = agent.followups()[0].clone();
        let Some(source) = message.source.as_goal() else {
            panic!("expected goal source")
        };
        assert_eq!(source.round, 1);
        let ContentBlock::Text { text } = &message.content[0] else {
            panic!("expected text")
        };
        assert!(text.contains("Objective: \"finish twice\"\nRound: 1/1"));

        test.driver.inbox_claimed(handle.clone(), &message);
        test.driver.session_event(
            handle.clone(),
            agent.session.clone(),
            DriverSessionEvent::UserMessage {
                message_id: message.id.clone(),
            },
        );
        test.goals.mutate(|goal| goal.rounds_started = 1);
        test.driver
            .agent_status(handle.clone(), AgentRuntimeStatus::Idle);

        eventually(|| {
            test.goals
                .view()
                .is_some_and(|goal| goal.phase == GoalPhase::Blocked)
        })
        .await;
        let goal = test.goals.view().unwrap();
        assert_eq!(goal.rounds_started, 1);
        assert_eq!(
            goal.blocked_reason,
            Some(GoalBlockReason {
                code: "round-limit".into(),
                message: "Goal reached its configured limit of 1 rounds.".into(),
            })
        );
        assert!(agent.followups().len() == 1);
        assert!(*test.sessions.count.lock().unwrap() >= 1);
    })
}

#[test]
fn checkpoint_failure_disarms_before_any_round_is_reserved() {
    block_on(async {
        let test = harness(goal(0, 8), true);
        let agent = TestAgent::new("session-flush-fails", 2);
        let handle = agent.as_handle();
        test.directory.add(handle.clone());
        test.driver.agent_created(handle.clone());
        test.driver.goal_changed(
            handle.clone(),
            GoalChanged {
                operation: GoalOperation::Create,
                goal_ref: GoalRef {
                    id: "goal-1".into(),
                    revision: 1,
                },
            },
        );

        eventually(|| {
            test.goals
                .view()
                .is_some_and(|goal| goal.activation == GoalActivation::Disarmed)
        })
        .await;
        assert!(agent.followups().is_empty());
        assert!(
            test.logger
                .warnings
                .lock()
                .unwrap()
                .iter()
                .any(|warning| warning.contains("durability checkpoint failed"))
        );
    })
}

#[test]
fn valid_claimed_reservation_enters_as_a_request_series() {
    block_on(async {
        let test = harness(goal(0, 2), false);
        let agent = TestAgent::new("session-pre-step", 3);
        let handle = agent.as_handle();
        test.directory.add(handle.clone());
        test.driver.agent_created(handle.clone());
        test.driver.goal_changed(
            handle.clone(),
            GoalChanged {
                operation: GoalOperation::Create,
                goal_ref: GoalRef {
                    id: "goal-1".into(),
                    revision: 1,
                },
            },
        );
        eventually(|| !agent.followups().is_empty()).await;
        let message = agent.followups()[0].clone();
        test.driver.inbox_claimed(handle.clone(), &message);

        let claimed = message.clone();
        let decision = test
            .driver
            .pre_step(
                handle.clone(),
                vec![message],
                PreStepSignal::default(),
                || async move { Ok(PreStepDecision::enter(vec![claimed])) },
            )
            .await
            .unwrap();
        match decision {
            PreStepDecision::Enter {
                starts_request_series,
                ..
            } => assert!(starts_request_series),
            PreStepDecision::Reject => panic!("valid reservation was rejected"),
        }
    })
}

#[test]
fn cancelled_claimed_round_pauses_at_idle() {
    block_on(async {
        let test = harness(goal(0, 2), false);
        let agent = TestAgent::new("session-cancelled", 4);
        let handle = agent.as_handle();
        test.directory.add(handle.clone());
        test.driver.agent_created(handle.clone());
        test.driver.goal_changed(
            handle.clone(),
            GoalChanged {
                operation: GoalOperation::Create,
                goal_ref: GoalRef {
                    id: "goal-1".into(),
                    revision: 1,
                },
            },
        );
        eventually(|| !agent.followups().is_empty()).await;
        let message = agent.followups()[0].clone();
        test.driver.inbox_claimed(handle.clone(), &message);
        test.driver.inbox_discarded(handle.clone(), &message);
        test.driver
            .agent_status(handle.clone(), AgentRuntimeStatus::Idle);

        let goal = test.goals.view().unwrap();
        assert_eq!(goal.phase, GoalPhase::Paused);
        assert_eq!(goal.activation, GoalActivation::Disarmed);
    })
}

#[test]
fn stale_reservation_is_rejected_restores_context_and_reschedules_exact_revision() {
    block_on(async {
        let test = harness(goal(0, 2), false);
        let agent = TestAgent::new("session-stale", 5);
        let handle = agent.as_handle();
        test.directory.add(handle.clone());
        test.driver.agent_created(handle.clone());
        test.driver.goal_changed(
            handle.clone(),
            GoalChanged {
                operation: GoalOperation::Create,
                goal_ref: GoalRef {
                    id: "goal-1".into(),
                    revision: 1,
                },
            },
        );
        eventually(|| !agent.followups().is_empty()).await;
        let reserved = agent.followups()[0].clone();

        let competing = create_user_message(
            vec![ContentBlock::Text {
                text: "human joined the pending batch".into(),
            }],
            MessageSource::User,
        );
        agent.followup(competing.clone()).unwrap();
        test.driver.inbox_inserted(handle.clone(), &competing);
        test.driver.inbox_claimed(handle.clone(), &reserved);

        let claimed_context = create_user_message(
            vec![ContentBlock::Text {
                text: "claimed context to restore".into(),
            }],
            MessageSource::User,
        );
        let round_zero = create_user_message(
            vec![ContentBlock::Text {
                text: "obsolete goal context".into(),
            }],
            MessageSource::Goal(GoalMessageSource {
                goal_id: "goal-1".into(),
                revision: 1,
                round: 0,
            }),
        );
        let messages = vec![reserved.clone(), claimed_context.clone(), round_zero];
        let decision = test
            .driver
            .pre_step(
                handle.clone(),
                messages,
                PreStepSignal::default(),
                || async { panic!("stale reservation must not enter the downstream chain") },
            )
            .await
            .unwrap();
        assert_eq!(decision, PreStepDecision::Reject);
        assert_eq!(
            agent.inner.next_step.lock().unwrap()[0].id,
            claimed_context.id
        );
        assert_eq!(agent.inner.next_step.lock().unwrap().len(), 1);

        test.driver
            .agent_status(handle.clone(), AgentRuntimeStatus::Idle);
        eventually(|| agent.followups().len() >= 3).await;
        let replacement = agent.followups()[2].clone();
        let source = replacement.source.as_goal().unwrap();
        assert_eq!(source.goal_id, "goal-1");
        assert_eq!(source.revision, 1);
        assert_eq!(source.round, 1);
        assert_ne!(replacement.id, reserved.id);
    })
}
