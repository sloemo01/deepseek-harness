//! Registration metadata, validation, execution, rendering, and presentation
//! behavior of the four model-facing Schedule tools.

use std::fmt;
use std::sync::Arc;

use dsh_llm_llm::units::u085a::ContentBlock;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::units::u026a::copy::*;
use crate::units::u026a::schema::{
    CALLER_ERROR_CODES, CREATE_ERROR_CODES, EDIT_ERROR_CODES, LIST_ERROR_CODES,
    create_output_schema, create_parameters, edit_output_schema, edit_parameters,
    list_output_schema, list_parameters, validate_json_schema, view_output_schema, view_parameters,
};
use crate::units::u026a::time::format_schedule_local_time;
use crate::units::u026a::types::*;

/// Registry-ready model-facing metadata of one Schedule tool. Execution is
/// supplied by [`ScheduleToolset`] because the native runtime integration owns
/// scoped registration and dispatch.
#[derive(Clone, Debug)]
pub struct ScheduleToolDefinition {
    pub name: &'static str,
    pub description: String,
    pub parameters: Value,
    pub output_schema: Value,
    /// `defineTool` installs the concurrency classifier only for the two read tools.
    pub has_concurrency_classifier: bool,
}

/// A pure generic pending card.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GenericCallView {
    pub card: &'static str,
    pub title: String,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<Value>,
}

fn present(title: &str, kind: &'static str, raw_input: Option<Value>) -> GenericCallView {
    GenericCallView {
        card: "generic",
        title: title.to_owned(),
        kind,
        raw_input,
    }
}

/// Failures that escape the tool body rather than becoming canonical tool values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScheduleToolInvokeError {
    InvalidArgs { violations: Vec<String> },
    InvalidDelegationDepth,
    UnknownTool { name: String },
}

impl ScheduleToolInvokeError {
    pub fn error_name(&self) -> &'static str {
        match self {
            Self::InvalidArgs { .. } => "ToolArgsError",
            Self::InvalidDelegationDepth => "SubagentError",
            Self::UnknownTool { .. } => "ToolError",
        }
    }

    pub fn error_code(&self) -> &'static str {
        match self {
            Self::InvalidArgs { .. } => "INVALID_ARGS",
            Self::InvalidDelegationDepth => "INVALID_DEPTH",
            Self::UnknownTool { .. } => "UNKNOWN_TOOL",
        }
    }
}

impl fmt::Display for ScheduleToolInvokeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidArgs { violations } => {
                write!(f, "invalid arguments: {}", violations.join("; "))
            }
            Self::InvalidDelegationDepth => f.write_str(INVALID_DEPTH_MESSAGE),
            Self::UnknownTool { name } => write!(f, "unknown tool {name:?}"),
        }
    }
}

impl std::error::Error for ScheduleToolInvokeError {}

/// Canonical `{ code, message }` error object. Field order is model-visible in
/// rendered compact JSON, so construct it in TypeScript literal order.
fn declared_error(code: &str, message: &str) -> Value {
    json!({"code":code,"message":message})
}

fn integer_argument(value: &Value) -> Option<i64> {
    if let Some(value) = value.as_i64() {
        return Some(value);
    }
    if let Some(value) = value.as_u64() {
        // Every out-of-i64 integer is also outside JavaScript's safe-integer
        // range. Forward a saturated sentinel so the Schedule service still
        // performs its required rejection instead of reading the field as absent.
        return Some(i64::try_from(value).unwrap_or(i64::MAX));
    }
    let value = value.as_f64()?;
    if value.fract() != 0.0 {
        return None;
    }
    if value > i64::MAX as f64 {
        Some(i64::MAX)
    } else if value < i64::MIN as f64 {
        Some(i64::MIN)
    } else {
        Some(value as i64)
    }
}

fn optional_integer_argument(object: &Map<String, Value>, key: &str) -> Option<i64> {
    object.get(key).and_then(integer_argument)
}

fn internal_error() -> Value {
    declared_error("internal_error", INTERNAL_ERROR_MESSAGE)
}

fn subagent_error() -> Value {
    declared_error("subagent_session", SUBAGENT_SESSION_MESSAGE)
}

fn error_declared(error: ScheduleOperationError, allowed_codes: &[&str]) -> Value {
    match error {
        ScheduleOperationError::Input(input) if allowed_codes.contains(&input.code.as_str()) => {
            declared_error(input.code.as_str(), &input.message)
        }
        _ => internal_error(),
    }
}

enum CallerGate {
    Allowed(ScheduleToolCaller),
    Refused(Value),
}

fn gate_caller(exec: &ScheduleToolRunContext) -> Result<CallerGate, ScheduleToolInvokeError> {
    let Some(caller) = &exec.caller else {
        return Ok(CallerGate::Refused(internal_error()));
    };
    match caller.delegation_depth {
        CallerDelegationDepth::Invalid => Err(ScheduleToolInvokeError::InvalidDelegationDepth),
        CallerDelegationDepth::Delegated => Ok(CallerGate::Refused(subagent_error())),
        CallerDelegationDepth::Root => Ok(CallerGate::Allowed(caller.clone())),
    }
}

/// Resolve one model target choice to a delivery destination. New Session
/// creation captures the caller's working directory and resolves its currently
/// composed preset at this point in the operation.
pub fn target_for(
    caller: &ScheduleToolCaller,
    target: &str,
) -> Result<ScheduleTargetRequest, ScheduleOperationError> {
    if target == "this_session" {
        return Ok(ScheduleTargetRequest::Session {
            session_id: caller.session_id.clone(),
        });
    }
    let agent_preset = match &caller.agent_preset {
        CallerAgentPreset::Unavailable => None,
        CallerAgentPreset::Resolved(preset) => Some(preset.clone()),
        CallerAgentPreset::Resolver(resolve) => resolve()?,
    };
    let create = ScheduleSessionCreateSpec {
        cwd: caller.cwd.clone(),
        agent_preset,
    };
    if target == "new_once" {
        Ok(ScheduleTargetRequest::NewOnce {
            create: Some(create),
        })
    } else {
        Ok(ScheduleTargetRequest::New {
            create: Some(create),
        })
    }
}

fn insert_serialized(map: &mut Map<String, Value>, key: &str, value: impl Serialize) {
    map.insert(
        key.to_owned(),
        serde_json::to_value(value).expect("schedule model JSON must be serializable"),
    );
}

/// Preserve timing, destination, and edit revision while withholding Host bookkeeping.
pub fn model_task_value(
    task: &ScheduleCatalogEntry,
) -> Result<Value, crate::units::u026a::time::ScheduleTimeFormatError> {
    let record = serde_json::to_value(&task.record).unwrap_or_else(|_| json!({}));
    let mut object = match record {
        Value::Object(object) => object,
        _ => Map::new(),
    };
    insert_serialized(&mut object, "target", &task.target);
    insert_serialized(&mut object, "status", &task.status);
    if let Some(updated_at) = &task.updated_at {
        object.insert("updatedAt".into(), json!(updated_at));
    }
    let scheduled_at_local = format_schedule_local_time(&task.record, task.record.scheduled_at())?;
    object.insert("scheduledAtLocal".into(), json!(scheduled_at_local));
    if let Some(last_delivery) = &task.last_delivery {
        object.insert(
            "lastDelivery".into(),
            json!({
                "scheduledAt": last_delivery.scheduled_at,
                "deliveredAt": last_delivery.delivered_at,
                "targetSessionId": last_delivery.target_session_id,
            }),
        );
    }
    Ok(Value::Object(object))
}

fn model_page_value(
    page: &ScheduleListResult,
) -> Result<Value, crate::units::u026a::time::ScheduleTimeFormatError> {
    let mut items = Vec::with_capacity(page.items.len());
    for task in &page.items {
        items.push(model_task_value(task)?);
    }
    Ok(json!({
        "items": items,
        "shown": page.shown,
        "total": page.total,
        "limit": page.limit,
        "offset": page.offset,
    }))
}

/// Deterministic model content for every canonical Schedule value.
pub fn render_value(value: &Value) -> Vec<ContentBlock> {
    vec![ContentBlock::Text {
        text: serde_json::to_string(value).unwrap_or_else(|_| "null".to_owned()),
    }]
}

/// The four Schedule tools over one resolved Host Schedule service facade.
///
/// Cordis scoped registration, injection-induced mounting/unmounting, and
/// disposal are owned by the runtime integration lane. This type preserves the
/// registration-time behavior that matters here: delivery limits are read once
/// when the plugin registers, definitions are stable thereafter, and execution
/// always acts for the caller supplied to the individual dispatch.
pub struct ScheduleToolset {
    service: Arc<dyn ScheduleServiceFacade>,
    new_session_interval_seconds: u64,
}

impl ScheduleToolset {
    pub fn new(service: Arc<dyn ScheduleServiceFacade>) -> Self {
        let new_session_interval_seconds = service.delivery_limits().new_session_interval_seconds;
        Self {
            service,
            new_session_interval_seconds,
        }
    }

    pub fn definitions(&self) -> Vec<ScheduleToolDefinition> {
        vec![
            ScheduleToolDefinition {
                name: "schedule_create",
                description: CREATE_DESCRIPTION.to_owned(),
                parameters: create_parameters(self.new_session_interval_seconds),
                output_schema: create_output_schema(),
                has_concurrency_classifier: false,
            },
            ScheduleToolDefinition {
                name: "schedule_list",
                description: LIST_DESCRIPTION.to_owned(),
                parameters: list_parameters(),
                output_schema: list_output_schema(),
                has_concurrency_classifier: true,
            },
            ScheduleToolDefinition {
                name: "schedule_view",
                description: VIEW_DESCRIPTION.to_owned(),
                parameters: view_parameters(),
                output_schema: view_output_schema(),
                has_concurrency_classifier: true,
            },
            ScheduleToolDefinition {
                name: "schedule_edit",
                description: EDIT_DESCRIPTION.to_owned(),
                parameters: edit_parameters(),
                output_schema: edit_output_schema(),
                has_concurrency_classifier: false,
            },
        ]
    }

    pub fn definition(&self, name: &str) -> Option<ScheduleToolDefinition> {
        self.definitions()
            .into_iter()
            .find(|definition| definition.name == name)
    }

    /// Shared guidance is present exactly when either mutation tool is visible
    /// in the assembling scope. Read-only scopes receive an empty section.
    pub fn system_prompt_text<'a>(
        visible_tools: impl IntoIterator<Item = &'a str>,
    ) -> &'static str {
        let visible = visible_tools.into_iter().collect::<Vec<_>>();
        if visible.contains(&"schedule_create") || visible.contains(&"schedule_edit") {
            MANAGEMENT_AUTHORIZATION
        } else {
            ""
        }
    }

    pub fn validate(&self, name: &str, args: &Value) -> Result<(), ScheduleToolInvokeError> {
        let definition =
            self.definition(name)
                .ok_or_else(|| ScheduleToolInvokeError::UnknownTool {
                    name: name.to_owned(),
                })?;
        let violations = validate_json_schema(&definition.parameters, args, "");
        if violations.is_empty() {
            Ok(())
        } else {
            Err(ScheduleToolInvokeError::InvalidArgs { violations })
        }
    }

    /// The classifier metadata is never model-visible. Read tools report true
    /// for validated input and false for malformed replay/input; mutation tools
    /// omit the classifier entirely, represented here as `None`.
    pub fn is_concurrency_safe(&self, name: &str, args: &Value) -> Option<bool> {
        if !matches!(name, "schedule_list" | "schedule_view") {
            return None;
        }
        Some(self.validate(name, args).is_ok())
    }

    /// Pure pending-card presentation. Invalid historical/replayed arguments
    /// fall back to the generic runtime presentation by returning `None`.
    pub fn present_call(&self, name: &str, args: &Value) -> Option<GenericCallView> {
        self.validate(name, args).ok()?;
        match name {
            "schedule_create" => Some(present(CREATE_TITLE, "other", args.get("title").cloned())),
            "schedule_list" => Some(present(LIST_TITLE, "read", None)),
            "schedule_view" => Some(present(VIEW_TITLE, "read", args.get("id").cloned())),
            "schedule_edit" => Some(present(
                if args.get("action").and_then(Value::as_str) == Some("delete") {
                    DELETE_TITLE
                } else {
                    EDIT_TITLE
                },
                "other",
                args.get("id").cloned(),
            )),
            _ => None,
        }
    }

    /// Execute one validated call and return only its canonical lossless JSON value.
    pub async fn execute(
        &self,
        name: &str,
        args: Value,
        exec: &ScheduleToolRunContext,
    ) -> Result<Value, ScheduleToolInvokeError> {
        self.validate(name, &args)?;
        match name {
            "schedule_create" => self.execute_create(&args, exec).await,
            "schedule_list" => self.execute_list(&args, exec).await,
            "schedule_view" => self.execute_view(&args, exec).await,
            "schedule_edit" => self.execute_edit(&args, exec).await,
            _ => Err(ScheduleToolInvokeError::UnknownTool {
                name: name.to_owned(),
            }),
        }
    }

    /// Execute and render the exact deterministic model content in one step.
    pub async fn execute_rendered(
        &self,
        name: &str,
        args: Value,
        exec: &ScheduleToolRunContext,
    ) -> Result<(Value, Vec<ContentBlock>), ScheduleToolInvokeError> {
        let value = self.execute(name, args, exec).await?;
        let content = render_value(&value);
        Ok((value, content))
    }

    async fn execute_create(
        &self,
        args: &Value,
        exec: &ScheduleToolRunContext,
    ) -> Result<Value, ScheduleToolInvokeError> {
        let caller = match gate_caller(exec)? {
            CallerGate::Allowed(caller) => caller,
            CallerGate::Refused(value) => return Ok(value),
        };
        let object = args
            .as_object()
            .expect("validated create arguments are an object");
        let target = object
            .get("target")
            .and_then(Value::as_str)
            .expect("validated create target is a string");
        let request = ScheduleCreateRequest {
            title: object
                .get("title")
                .and_then(Value::as_str)
                .expect("validated create title is a string")
                .to_owned(),
            prompt: object
                .get("prompt")
                .and_then(Value::as_str)
                .expect("validated create prompt is a string")
                .to_owned(),
            timing: ScheduleTiming::rrule(
                object
                    .get("rrule")
                    .and_then(Value::as_str)
                    .expect("validated create rrule is a string"),
            ),
            target: Some(match target_for(&caller, target) {
                Ok(target) => target,
                Err(error) => return Ok(error_declared(error, &CREATE_ERROR_CODES)),
            }),
        };
        match self
            .service
            .create(request, caller.session_id, exec.cancellation.clone())
            .await
        {
            Ok(task) => Ok(model_task_value(&task).unwrap_or_else(|_| internal_error())),
            Err(error) => Ok(error_declared(error, &CREATE_ERROR_CODES)),
        }
    }

    async fn execute_list(
        &self,
        args: &Value,
        exec: &ScheduleToolRunContext,
    ) -> Result<Value, ScheduleToolInvokeError> {
        match gate_caller(exec)? {
            CallerGate::Allowed(_) => {}
            CallerGate::Refused(value) => return Ok(value),
        }
        let object = args
            .as_object()
            .expect("validated list arguments are an object");
        let request = ScheduleListRequest {
            active: object.get("active").and_then(Value::as_bool),
            limit: optional_integer_argument(object, "limit"),
            offset: optional_integer_argument(object, "offset"),
        };
        match self.service.list(request).await {
            Ok(page) => Ok(model_page_value(&page).unwrap_or_else(|_| internal_error())),
            Err(error) => Ok(error_declared(error, &LIST_ERROR_CODES)),
        }
    }

    async fn execute_view(
        &self,
        args: &Value,
        exec: &ScheduleToolRunContext,
    ) -> Result<Value, ScheduleToolInvokeError> {
        match gate_caller(exec)? {
            CallerGate::Allowed(_) => {}
            CallerGate::Refused(value) => return Ok(value),
        }
        let id = args
            .get("id")
            .and_then(Value::as_str)
            .expect("validated view id is a string")
            .to_owned();
        match self.service.view(ScheduleViewRequest { id }).await {
            Ok(ScheduleViewResult::Entry(task)) => {
                Ok(model_task_value(&task).unwrap_or_else(|_| internal_error()))
            }
            Ok(ScheduleViewResult::NotFound(miss)) => {
                Ok(serde_json::to_value(miss).unwrap_or_else(|_| internal_error()))
            }
            Err(error) => Ok(error_declared(error, &CALLER_ERROR_CODES)),
        }
    }

    async fn execute_edit(
        &self,
        args: &Value,
        exec: &ScheduleToolRunContext,
    ) -> Result<Value, ScheduleToolInvokeError> {
        let caller = match gate_caller(exec)? {
            CallerGate::Allowed(caller) => caller,
            CallerGate::Refused(value) => return Ok(value),
        };
        let object = args
            .as_object()
            .expect("validated edit arguments are an object");
        let id = object
            .get("id")
            .and_then(Value::as_str)
            .expect("validated edit id is a string")
            .to_owned();
        let expected_updated_at = object
            .get("expectedUpdatedAt")
            .and_then(Value::as_str)
            .map_or(ExpectedUpdatedAt::Unspecified, |value| {
                ExpectedUpdatedAt::Value(value.to_owned())
            });
        let action = object
            .get("action")
            .and_then(Value::as_str)
            .expect("validated edit action is a string");
        let request = if action == "delete" {
            if ["title", "prompt", "rrule", "target", "active"]
                .iter()
                .any(|field| object.contains_key(*field))
            {
                return Ok(declared_error("invalid_selector", DELETE_ONLY_MESSAGE));
            }
            ScheduleEditRequest::Delete {
                id,
                expected_updated_at,
            }
        } else {
            let patch = SchedulePatch {
                title: object
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                prompt: object
                    .get("prompt")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                timing: object
                    .get("rrule")
                    .and_then(Value::as_str)
                    .map(|rrule| ScheduleTiming::rrule(rrule.to_owned())),
                target: match object.get("target").and_then(Value::as_str) {
                    Some(target) => match target_for(&caller, target) {
                        Ok(target) => Some(target),
                        Err(error) => return Ok(error_declared(error, &EDIT_ERROR_CODES)),
                    },
                    None => None,
                },
                active: object.get("active").and_then(Value::as_bool),
            };
            if patch.is_empty() {
                return Ok(declared_error("invalid_selector", UPDATE_FIELD_MESSAGE));
            }
            ScheduleEditRequest::Update {
                id,
                patch,
                expected_updated_at,
            }
        };
        match self
            .service
            .edit(request, caller.session_id, exec.cancellation.clone())
            .await
        {
            Ok(ScheduleEditResult::Entry(task)) => {
                Ok(model_task_value(&task).unwrap_or_else(|_| internal_error()))
            }
            Ok(ScheduleEditResult::Deleted(deleted)) => {
                Ok(serde_json::to_value(deleted).unwrap_or_else(|_| internal_error()))
            }
            Ok(ScheduleEditResult::NotFound(miss)) => {
                Ok(serde_json::to_value(miss).unwrap_or_else(|_| internal_error()))
            }
            Ok(ScheduleEditResult::Conflict(conflict)) => {
                Ok(serde_json::to_value(conflict).unwrap_or_else(|_| internal_error()))
            }
            Err(error) => Ok(error_declared(error, &EDIT_ERROR_CODES)),
        }
    }
}
