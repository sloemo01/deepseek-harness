use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use dsh_core_agent::CancelSource;
use serde_json::{Value, json};

use super::*;

fn entry() -> ScheduleCatalogEntry {
    ScheduleCatalogEntry {
        record: ScheduleRecord::RRule {
            id: "schedule-1".into(),
            title: "Queue check".into(),
            prompt: "Check the queue".into(),
            rrule: "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY".into(),
            scheduled_at: "2026-09-16T01:00:00.000Z".into(),
        },
        target: ScheduleTarget::Session {
            session_id: "original".into(),
        },
        involved_session_ids: vec!["original".into()],
        status: ScheduleStatus::Active,
        created_at: Some("2026-09-16T00:00:00.000Z".into()),
        updated_at: Some("2026-09-16T00:00:00.000Z".into()),
        execution_active: None,
        delivery_floor_ends_at: None,
        last_delivery: Some(ScheduleDeliveryReceipt {
            scheduled_at: "2026-09-16T01:00:00.000Z".into(),
            delivered_at: "2026-09-16T01:00:00.000Z".into(),
            message_id: "message-1".into(),
            target_session_id: "original".into(),
        }),
    }
}

struct MockService {
    entry: ScheduleCatalogEntry,
    create_requests: Mutex<Vec<ScheduleCreateRequest>>,
    edit_requests: Mutex<Vec<ScheduleEditRequest>>,
    list_requests: Mutex<Vec<ScheduleListRequest>>,
}

impl MockService {
    fn new() -> Self {
        Self {
            entry: entry(),
            create_requests: Mutex::new(Vec::new()),
            edit_requests: Mutex::new(Vec::new()),
            list_requests: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl ScheduleServiceFacade for MockService {
    fn delivery_limits(&self) -> ScheduleDeliveryLimits {
        ScheduleDeliveryLimits {
            new_session_interval_seconds: 900,
        }
    }

    async fn create(
        &self,
        request: ScheduleCreateRequest,
        _actor_session_id: SessionId,
        _cancellation: dsh_core_agent::Cancellation,
    ) -> Result<ScheduleCatalogEntry, ScheduleOperationError> {
        self.create_requests.lock().unwrap().push(request);
        Ok(self.entry.clone())
    }

    async fn list(
        &self,
        request: ScheduleListRequest,
    ) -> Result<ScheduleListResult, ScheduleOperationError> {
        self.list_requests.lock().unwrap().push(request);
        Ok(ScheduleListResult {
            items: vec![self.entry.clone()],
            shown: 1,
            total: 1,
            limit: 100,
            offset: 0,
        })
    }

    async fn view(
        &self,
        request: ScheduleViewRequest,
    ) -> Result<ScheduleViewResult, ScheduleOperationError> {
        let id = request.id;
        if id == self.entry.record.id() {
            Ok(ScheduleViewResult::Entry(self.entry.clone()))
        } else {
            Ok(ScheduleViewResult::NotFound(ScheduleNotFoundResult {
                id,
                code: ScheduleNotFoundCode::ScheduleNotFound,
            }))
        }
    }

    async fn edit(
        &self,
        request: ScheduleEditRequest,
        _actor_session_id: SessionId,
        _cancellation: dsh_core_agent::Cancellation,
    ) -> Result<ScheduleEditResult, ScheduleOperationError> {
        self.edit_requests.lock().unwrap().push(request);
        Ok(ScheduleEditResult::Entry(self.entry.clone()))
    }
}

fn exec(caller: Option<ScheduleToolCaller>) -> (ScheduleToolRunContext, CancelSource) {
    let (source, cancellation) = CancelSource::new();
    (
        ScheduleToolRunContext {
            caller,
            cancellation,
            arguments: json!({}),
        },
        source,
    )
}

fn caller() -> ScheduleToolCaller {
    ScheduleToolCaller {
        session_id: "original".into(),
        cwd: Some("/work".into()),
        agent_preset: CallerAgentPreset::Resolved("research".into()),
        delegation_depth: CallerDelegationDepth::Root,
    }
}

fn toolset() -> (ScheduleToolset, Arc<MockService>) {
    let service = Arc::new(MockService::new());
    (ScheduleToolset::new(service.clone()), service)
}

#[test]
fn serializes_authoritative_timing_order_and_strips_host_bookkeeping() {
    let value = model_task_value(&entry()).unwrap();
    assert_eq!(
        serde_json::to_string(&value).unwrap(),
        "{\"id\":\"schedule-1\",\"kind\":\"rrule\",\"title\":\"Queue check\",\"prompt\":\"Check the queue\",\"rrule\":\"DTSTART:20260916T010000Z\\nRRULE:FREQ=DAILY\",\"scheduledAt\":\"2026-09-16T01:00:00.000Z\",\"target\":{\"kind\":\"session\",\"sessionId\":\"original\"},\"status\":\"active\",\"updatedAt\":\"2026-09-16T00:00:00.000Z\",\"scheduledAtLocal\":\"2026-09-16T01:00:00+00:00\",\"lastDelivery\":{\"scheduledAt\":\"2026-09-16T01:00:00.000Z\",\"deliveredAt\":\"2026-09-16T01:00:00.000Z\",\"targetSessionId\":\"original\"}}"
    );
}

#[test]
fn target_description_names_configured_spacing() {
    assert!(target_help(900).contains("at most once every 15 minutes"));
    assert!(target_help(90).contains("at most once every 90 seconds"));
    assert!(!target_help(60).contains("at most once every"));
}

#[tokio::test]
async fn create_resolves_new_once_target_and_projects_task() {
    let (tools, service) = toolset();
    let (exec, _source) = exec(Some(caller()));
    let value = tools
        .execute(
            "schedule_create",
            json!({
                "title":"Queue check",
                "prompt":"Check the queue",
                "rrule":"DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY",
                "target":"new_once"
            }),
            &exec,
        )
        .await
        .unwrap();
    assert_eq!(
        value["scheduledAtLocal"],
        json!("2026-09-16T01:00:00+00:00")
    );
    let request = service.create_requests.lock().unwrap()[0].clone();
    assert_eq!(
        request.target,
        Some(ScheduleTargetRequest::NewOnce {
            create: Some(ScheduleSessionCreateSpec {
                cwd: Some("/work".into()),
                agent_preset: Some("research".into()),
            })
        })
    );
}

#[tokio::test]
async fn caller_gates_are_canonical_values() {
    let (tools, _) = toolset();
    let (agentless, _source) = exec(None);
    assert_eq!(
        tools
            .execute("schedule_list", json!({}), &agentless)
            .await
            .unwrap(),
        json!({"code":"internal_error","message":"The schedule operation failed."})
    );
    let mut delegated = caller();
    delegated.delegation_depth = CallerDelegationDepth::Delegated;
    let (child, _source) = exec(Some(delegated));
    assert_eq!(
        tools
            .execute("schedule_list", json!({}), &child)
            .await
            .unwrap(),
        json!({"code":"subagent_session","message":"A delegated subagent cannot use scheduled tasks."})
    );
    let mut invalid = caller();
    invalid.delegation_depth = CallerDelegationDepth::Invalid;
    let (invalid_exec, _source) = exec(Some(invalid));
    let error = tools
        .execute("schedule_list", json!({}), &invalid_exec)
        .await
        .unwrap_err();
    assert_eq!(error.error_code(), "INVALID_DEPTH");
    assert_eq!(
        error.to_string(),
        "agent subagentDepth must be a non-negative safe integer"
    );
}

#[tokio::test]
async fn edit_selector_errors_precede_service() {
    let (tools, service) = toolset();
    let (exec, _source) = exec(Some(caller()));
    assert_eq!(
        tools
            .execute(
                "schedule_edit",
                json!({"id":"schedule-1","action":"delete","title":"Renamed"}),
                &exec,
            )
            .await
            .unwrap(),
        json!({"code":"invalid_selector","message":"delete accepts only id, action, and expectedUpdatedAt."})
    );
    assert_eq!(
        tools
            .execute(
                "schedule_edit",
                json!({"id":"schedule-1","action":"update"}),
                &exec,
            )
            .await
            .unwrap(),
        json!({"code":"invalid_selector","message":"update requires at least one of title, prompt, rrule, target, or active."})
    );
    assert!(service.edit_requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn list_ignores_undeclared_open_root_properties() {
    let (tools, service) = toolset();
    let (exec, _source) = exec(Some(caller()));
    let value = tools
        .execute(
            "schedule_list",
            json!({"sessionId":"original","limit":1.0,"offset":2.0}),
            &exec,
        )
        .await
        .unwrap();
    assert_eq!(value["shown"], json!(1));
    assert_eq!(
        service.list_requests.lock().unwrap()[0],
        ScheduleListRequest {
            active: None,
            limit: Some(1),
            offset: Some(2),
        }
    );
}

#[test]
fn validation_and_presentation_match_define_tool_semantics() {
    let (tools, _) = toolset();
    let error = tools
        .validate(
            "schedule_create",
            &json!({"title":"x","prompt":"p","rrule":"r","target":"session"}),
        )
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "invalid arguments: \"target\" must be one of [\"this_session\",\"new_once\",\"new\"]"
    );
    assert_eq!(
        tools.present_call(
            "schedule_create",
            &json!({"title":"Queue check","prompt":"p","rrule":"r","target":"new"}),
        ),
        Some(GenericCallView {
            card: "generic",
            title: CREATE_TITLE.into(),
            kind: "other",
            raw_input: Some(Value::String("Queue check".into())),
        })
    );
    assert!(
        tools
            .present_call("schedule_create", &json!({"title":42}))
            .is_none()
    );
    assert_eq!(
        tools.is_concurrency_safe("schedule_list", &json!({})),
        Some(true)
    );
    assert_eq!(
        tools.is_concurrency_safe("schedule_create", &json!({})),
        None
    );
}

#[test]
fn local_time_uses_rrule_zone() {
    let record = ScheduleRecord::RRule {
        id: "schedule-1".into(),
        title: "Weekly check".into(),
        prompt: "Check".into(),
        rrule: "DTSTART;TZID=Asia/Singapore:20260921T080000\nRRULE:FREQ=WEEKLY;BYDAY=MO".into(),
        scheduled_at: "2026-09-21T00:00:00.000Z".into(),
    };
    assert_eq!(
        format_schedule_local_time(&record, record.scheduled_at()).unwrap(),
        "2026-09-21T08:00:00+08:00"
    );
}

fn catalog_with_record(record: ScheduleRecord) -> ScheduleCatalogEntry {
    ScheduleCatalogEntry {
        record,
        target: ScheduleTarget::Session {
            session_id: "original".into(),
        },
        involved_session_ids: vec!["original".into()],
        status: ScheduleStatus::Active,
        created_at: Some("2026-09-16T00:00:00.000Z".into()),
        updated_at: Some("2026-09-16T00:00:00.000Z".into()),
        execution_active: None,
        delivery_floor_ends_at: None,
        last_delivery: None,
    }
}

#[test]
fn model_tasks_validate_against_output_schema_for_every_timing_kind() {
    let records = vec![
        ScheduleRecord::RRule {
            id: "typed-task".into(),
            title: "Typed task".into(),
            prompt: "Do the task".into(),
            rrule: "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY".into(),
            scheduled_at: "2026-09-16T01:00:00.000Z".into(),
        },
        ScheduleRecord::Cron {
            id: "typed-task".into(),
            title: "Typed task".into(),
            prompt: "Do the task".into(),
            expression: "0 1 * * *".into(),
            time_zone: "UTC".into(),
            scheduled_at: "2026-09-16T01:00:00.000Z".into(),
        },
        ScheduleRecord::Every {
            id: "typed-task".into(),
            title: "Typed task".into(),
            prompt: "Do the task".into(),
            every_seconds: 60,
            scheduled_at: "2026-09-16T01:00:00.000Z".into(),
        },
        ScheduleRecord::After {
            id: "typed-task".into(),
            title: "Typed task".into(),
            prompt: "Do the task".into(),
            after_seconds: 3600,
            scheduled_at: "2026-09-16T01:00:00.000Z".into(),
        },
        ScheduleRecord::At {
            id: "typed-task".into(),
            title: "Typed task".into(),
            prompt: "Do the task".into(),
            scheduled_at: "2026-09-16T01:00:00.000Z".into(),
        },
        ScheduleRecord::Daily {
            id: "typed-task".into(),
            title: "Typed task".into(),
            prompt: "Do the task".into(),
            time: "01:00:00.000".into(),
            time_zone: "UTC".into(),
            scheduled_at: "2026-09-16T01:00:00.000Z".into(),
        },
        ScheduleRecord::Weekly {
            id: "typed-task".into(),
            title: "Typed task".into(),
            prompt: "Do the task".into(),
            time: "01:00:00.000".into(),
            time_zone: "UTC".into(),
            weekdays: vec![3],
            scheduled_at: "2026-09-16T01:00:00.000Z".into(),
        },
    ];
    for record in records {
        let value = model_task_value(&catalog_with_record(record)).unwrap();
        assert_eq!(
            validate_json_schema(&view_output_schema(), &value, ""),
            Vec::<String>::new(),
            "{value}"
        );
        assert_eq!(
            validate_json_schema(&edit_output_schema(), &value, ""),
            Vec::<String>::new(),
            "{value}"
        );
    }
}

#[test]
fn catalog_entry_round_trips_flat_timing_and_camel_case_target() {
    let value = serde_json::to_value(entry()).unwrap();
    assert_eq!(value["kind"], json!("rrule"));
    assert_eq!(
        value["target"],
        json!({"kind":"session","sessionId":"original"})
    );
    assert!(value.get("record").is_none());
    let decoded: ScheduleCatalogEntry = serde_json::from_value(value).unwrap();
    assert_eq!(decoded, entry());
}

#[test]
fn edit_request_wire_shape_preserves_action_patch_and_revision_order() {
    let request = ScheduleEditRequest::Update {
        id: "schedule-1".into(),
        patch: SchedulePatch {
            title: Some("Renamed".into()),
            ..SchedulePatch::default()
        },
        expected_updated_at: ExpectedUpdatedAt::Value("2026-09-16T00:00:00.000Z".into()),
    };
    assert_eq!(
        serde_json::to_string(&request).unwrap(),
        r#"{"id":"schedule-1","action":"update","patch":{"title":"Renamed"},"expectedUpdatedAt":"2026-09-16T00:00:00.000Z"}"#
    );
}

#[test]
fn parameter_schemas_are_open_roots_with_exact_requiredness_and_copy() {
    let create = create_parameters(900);
    assert_eq!(create["type"], json!("object"));
    assert!(create.get("additionalProperties").is_none());
    assert_eq!(
        create["required"],
        json!(["title", "prompt", "rrule", "target"])
    );
    assert_eq!(
        create["properties"]["target"]["enum"],
        json!(["this_session", "new_once", "new"])
    );
    assert!(
        create["properties"]["target"]["description"]
            .as_str()
            .unwrap()
            .contains("at most once every 15 minutes")
    );
    assert!(
        create["properties"]["rrule"]["description"]
            .as_str()
            .unwrap()
            .contains("DTSTART;TZID=Asia/Singapore:20260901T080000\\nRRULE:FREQ=MONTHLY")
    );
    assert!(list_parameters().get("required").is_none());
    assert_eq!(view_parameters()["required"], json!(["id"]));
    assert_eq!(edit_parameters()["required"], json!(["id", "action"]));
}

#[tokio::test]
async fn list_forwards_negative_page_values_to_service_validation() {
    let (tools, service) = toolset();
    let (exec, _source) = exec(Some(caller()));
    tools
        .execute("schedule_list", json!({"offset":-1}), &exec)
        .await
        .unwrap();
    assert_eq!(
        service.list_requests.lock().unwrap()[0],
        ScheduleListRequest {
            active: None,
            limit: None,
            offset: Some(-1),
        }
    );
}

#[test]
fn target_resolution_is_lazy_and_uses_the_dynamic_preset_resolver() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let mut caller = caller();
    caller.agent_preset = CallerAgentPreset::Resolver(Arc::new(move || {
        counted.fetch_add(1, Ordering::Relaxed);
        Ok(Some("research".to_owned()))
    }));
    assert_eq!(
        target_for(&caller, "this_session").unwrap(),
        ScheduleTargetRequest::Session {
            session_id: "original".into()
        }
    );
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert_eq!(
        target_for(&caller, "new_once").unwrap(),
        ScheduleTargetRequest::NewOnce {
            create: Some(ScheduleSessionCreateSpec {
                cwd: Some("/work".into()),
                agent_preset: Some("research".into()),
            })
        }
    );
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn preset_resolver_failure_is_withheld_as_internal_error() {
    let (tools, service) = toolset();
    let mut caller = caller();
    caller.agent_preset = CallerAgentPreset::Resolver(Arc::new(|| {
        Err(ScheduleOperationError::internal("private registry failure"))
    }));
    let (exec, _source) = exec(Some(caller));
    assert_eq!(
        tools
            .execute(
                "schedule_create",
                json!({
                    "title":"Queue check",
                    "prompt":"Check the queue",
                    "rrule":"DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY",
                    "target":"new_once"
                }),
                &exec,
            )
            .await
            .unwrap(),
        json!({"code":"internal_error","message":"The schedule operation failed."})
    );
    assert!(service.create_requests.lock().unwrap().is_empty());
}

#[derive(Default)]
struct MockRegistryState {
    tools: Mutex<std::collections::HashMap<(String, String), String>>,
    section: Mutex<Option<ScheduleSystemPromptSection>>,
    log: Mutex<Vec<String>>,
    fail_tool: Mutex<Option<String>>,
}

#[derive(Clone, Default)]
struct MockRegistries {
    state: Arc<MockRegistryState>,
}

impl ScopedToolRegistryFacade for MockRegistries {
    fn register_tool(
        &self,
        scope: &ScheduleScopeKey,
        registration: ScheduleToolRegistration,
    ) -> Result<RegistrationDisposer, ScheduleRegistrationError> {
        let name = registration.definition.name.to_owned();
        if self.state.fail_tool.lock().unwrap().as_ref() == Some(&name) {
            return Err(ScheduleRegistrationError::new(
                "tools.register",
                format!("duplicate {name}"),
            ));
        }
        self.state
            .tools
            .lock()
            .unwrap()
            .insert((scope.0.clone(), name.clone()), name.clone());
        self.state.log.lock().unwrap().push(format!("add:{name}"));
        let state = self.state.clone();
        let key = (scope.0.clone(), name.clone());
        Ok(Box::new(move || {
            state.tools.lock().unwrap().remove(&key);
            state.log.lock().unwrap().push(format!("remove:{}", key.1));
        }))
    }

    fn tool_visible(&self, name: &str, requesting_scope: &ScheduleScopeKey) -> bool {
        self.state
            .tools
            .lock()
            .unwrap()
            .contains_key(&(requesting_scope.0.clone(), name.to_owned()))
    }
}

impl SystemPromptRegistryFacade for MockRegistries {
    fn register_section(
        &self,
        _scope: &ScheduleScopeKey,
        section: ScheduleSystemPromptSection,
    ) -> Result<RegistrationDisposer, ScheduleRegistrationError> {
        *self.state.section.lock().unwrap() = Some(section);
        self.state.log.lock().unwrap().push("add:prompt".to_owned());
        let state = self.state.clone();
        Ok(Box::new(move || {
            *state.section.lock().unwrap() = None;
            state.log.lock().unwrap().push("remove:prompt".to_owned());
        }))
    }
}

#[test]
fn registration_orders_effects_projects_dynamic_guidance_and_disposes_in_reverse() {
    let (tools, _) = toolset();
    let registries = MockRegistries::default();
    let scope = ScheduleScopeKey::new("agent-scope");
    let mut mount = register_schedule_tools(
        &scope,
        Arc::new(tools),
        Arc::new(registries.clone()),
        Arc::new(registries.clone()),
    )
    .unwrap();
    assert_eq!(registries.state.tools.lock().unwrap().len(), 4);
    let section = registries.state.section.lock().unwrap().clone().unwrap();
    assert_eq!(section.name, SYSTEM_PROMPT_SECTION_NAME);
    assert_eq!(section.order_key, SYSTEM_PROMPT_ORDER_KEY);
    assert_eq!((section.text)(&scope), MANAGEMENT_AUTHORIZATION);
    registries
        .state
        .tools
        .lock()
        .unwrap()
        .remove(&(scope.0.clone(), "schedule_create".to_owned()));
    registries
        .state
        .tools
        .lock()
        .unwrap()
        .remove(&(scope.0.clone(), "schedule_edit".to_owned()));
    assert_eq!((section.text)(&scope), "");
    drop(section);
    mount.dispose();
    assert!(registries.state.tools.lock().unwrap().is_empty());
    assert!(registries.state.section.lock().unwrap().is_none());
    assert_eq!(
        registries.state.log.lock().unwrap().clone(),
        vec![
            "add:prompt",
            "add:schedule_create",
            "add:schedule_list",
            "add:schedule_view",
            "add:schedule_edit",
            "remove:schedule_edit",
            "remove:schedule_view",
            "remove:schedule_list",
            "remove:schedule_create",
            "remove:prompt",
        ]
    );
}

#[test]
fn registration_failure_rolls_back_partial_mount_newest_first() {
    let (tools, _) = toolset();
    let registries = MockRegistries::default();
    *registries.state.fail_tool.lock().unwrap() = Some("schedule_list".to_owned());
    let scope = ScheduleScopeKey::new("agent-scope");
    let error = register_schedule_tools(
        &scope,
        Arc::new(tools),
        Arc::new(registries.clone()),
        Arc::new(registries.clone()),
    )
    .unwrap_err();
    assert_eq!(error.operation, "tools.register");
    assert!(registries.state.tools.lock().unwrap().is_empty());
    assert!(registries.state.section.lock().unwrap().is_none());
    assert_eq!(
        registries.state.log.lock().unwrap().clone(),
        vec![
            "add:prompt",
            "add:schedule_create",
            "remove:schedule_create",
            "remove:prompt",
        ]
    );
}
