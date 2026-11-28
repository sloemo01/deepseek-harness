//! MCP tool bridge: deterministic naming, canonical result adaptation,
//! structured-output validation, image admission, and generation-safe registry sync.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use dsh_attachment_attachment::units::u009a::{
    AttachmentStore, ImageAttachmentRef, ImageMediaType, SaveImageAttachment,
    is_image_admission_error_code,
};
use dsh_core_tools::units::u022a::json_schema::assert_supported_json_schema;
use dsh_prelude::bytes::Bytes;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use super::diagnostic::{
    McpLocalError, McpToolError, McpToolErrorCode, mcp_request_error, tool_registration_error,
};
use super::tool_runtime::{
    ContentBlock, McpLogger, McpToolLoaderFacade, ToolDefinition, ToolDisposers, ToolExecution,
    ToolExecutionError, ToolOutputDefinition, ToolRegistryFacade,
};

/// DeepSeek function-name contract: at most 64 UTF-16 code units.
pub const MAX_PUBLIC_NAME_LENGTH: usize = 64;
/// Hex chars of the SHA-256 identity hash appended on lossy normalization.
pub const HASH_LENGTH: usize = 12;

/// Derive the model-facing public name for one MCP tool.
///
/// This deliberately counts and replaces JavaScript UTF-16 code units, not Rust
/// scalar values. An astral character is two invalid UTF-16 units in the oracle
/// and therefore becomes two underscores.
pub fn public_tool_name(server_name: &str, raw_name: &str) -> String {
    let joined = format!("mcp__{server_name}__{raw_name}");
    let normalized_units = joined
        .encode_utf16()
        .map(|unit| match unit {
            45 | 48..=57 | 65..=90 | 95 | 97..=122 => unit,
            _ => u16::from(b'_'),
        })
        .collect::<Vec<_>>();
    let normalized = String::from_utf16(&normalized_units).expect("ASCII-only normalized name");
    if normalized == joined && normalized_units.len() <= MAX_PUBLIC_NAME_LENGTH {
        return normalized;
    }
    let hash = Sha256::digest(format!("{server_name}\0{raw_name}").as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let prefix_len = MAX_PUBLIC_NAME_LENGTH - HASH_LENGTH - 1;
    let prefix = normalized
        .encode_utf16()
        .take(prefix_len)
        .collect::<Vec<_>>();
    let prefix = String::from_utf16(&prefix).expect("ASCII-only normalized prefix");
    format!("{prefix}_{}", &hash[..HASH_LENGTH])
}

/// One upstream tool row after `tools/list` wire decoding.
#[derive(Clone, Debug)]
pub struct McpListedTool {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub output_schema: Option<Value>,
    pub task_required: bool,
}

impl McpListedTool {
    pub fn from_wire(value: &Value) -> Result<Self, String> {
        let object = value.as_object().ok_or("tool row must be an object")?;
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .ok_or("tool row requires a string name")?;
        let input_schema = object
            .get("inputSchema")
            .cloned()
            .ok_or("tool row requires inputSchema")?;
        let task_required = object
            .get("execution")
            .and_then(|execution| execution.get("taskSupport"))
            .and_then(Value::as_str)
            == Some("required");
        Ok(Self {
            name: name.to_owned(),
            description: object
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            input_schema,
            output_schema: object.get("outputSchema").cloned(),
            task_required,
        })
    }
}

/// Transport/SDK failure classified at the native boundary.
#[derive(Clone, Debug)]
pub struct McpClientCallFailure {
    pub detail: String,
    pub code: Option<McpToolErrorCode>,
}

/// Client seam used by the bridge. Implementations own protocol cancellation
/// and must settle the exact request they accepted.
#[async_trait]
pub trait McpToolClient: Send + Sync {
    fn offers_tools(&self) -> bool;
    async fn list_tools(
        &self,
        signal: &CancellationToken,
    ) -> Result<Vec<McpListedTool>, McpClientCallFailure>;
    async fn call_tool(
        &self,
        raw_name: &str,
        arguments: Map<String, Value>,
        signal: &CancellationToken,
        timeout: Duration,
    ) -> Result<Value, McpClientCallFailure>;
}

/// Model information used only for positive image-capability proof.
#[derive(Clone, Debug, Default)]
pub struct McpModelInfo {
    pub input_modalities: Option<Vec<String>>,
}

/// LLM route seam consumed by image admission.
#[async_trait]
pub trait LlmRouteFacade: Send + Sync {
    async fn resolve_model_info(
        &self,
        provider: &str,
        model: &str,
        signal: &CancellationToken,
    ) -> Result<McpModelInfo, String>;
}

/// Optional services resolved by the plugin context.
#[derive(Clone, Default)]
pub struct ToolBridgeServices {
    pub attachments: Option<Arc<dyn AttachmentStore>>,
    pub llm: Option<Arc<dyn LlmRouteFacade>>,
}

/// Options relevant to tool bridging.
pub struct ToolBridgeOptions {
    pub server_name: String,
    pub tool_call_timeout_ms: u64,
    /// Generation cancellation combined with each tool execution's signal.
    pub signal: CancellationToken,
    /// Remove secret values from failures before they reach callers.
    pub redact: Option<Arc<dyn Fn(&str) -> String + Send + Sync>>,
    /// On-demand loading publication instead of direct registry registration.
    pub loader: Option<Arc<dyn McpToolLoaderFacade>>,
}

/// A tool's compiled structured-output check, or why compilation failed.
pub enum OutputCheck {
    CompileError(String),
    Valid(jsonschema::Validator),
}

/// Compile one advertised output schema with the JSON Schema validator.
pub fn compile_output_check(tool: &McpListedTool) -> Option<OutputCheck> {
    let schema = tool.output_schema.as_ref()?;
    match jsonschema::draft7::options().build(schema) {
        Ok(validator) => Some(OutputCheck::Valid(validator)),
        Err(error) => Some(OutputCheck::CompileError(error.to_string())),
    }
}

impl OutputCheck {
    /// Why the value violates the advertised output schema, if it does.
    pub fn check(&self, structured: Option<&Value>) -> Option<String> {
        match self {
            Self::CompileError(error) => {
                Some(format!("its output schema cannot be compiled: {error}"))
            }
            Self::Valid(validator) => {
                let Some(structured) = structured else {
                    return Some(
                        "the tool has an output schema but returned no structured content".into(),
                    );
                };
                match validator.validate(structured) {
                    Ok(()) => None,
                    Err(error) => Some(format!(
                        "structured content does not match the output schema: {error}"
                    )),
                }
            }
        }
    }
}

/// Keep a supported advertised schema; unsupported MCP vocabulary falls back to JsonValue.
pub fn supported_output_schema(candidate: Option<&Value>) -> Option<Value> {
    let candidate = candidate?;
    assert_supported_json_schema(candidate).ok()?;
    Some(candidate.clone())
}

/// Fields read from canonical content, including policy-owned value replacements.
#[derive(Clone, Debug, Default)]
pub struct McpContentBlock {
    pub kind: String,
    pub text: Option<String>,
    pub mime_type: Option<String>,
    pub data: Option<String>,
    pub name: Option<String>,
    pub uri: Option<String>,
}

impl McpContentBlock {
    fn from_value(value: &Map<String, Value>) -> Self {
        let string = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
        Self {
            kind: string("type").unwrap_or_default(),
            text: string("text"),
            mime_type: string("mimeType"),
            data: string("data"),
            name: string("name"),
            uri: string("uri"),
        }
    }
}

fn is_record(value: &Value) -> bool {
    value.as_object().is_some()
}

/// Whether an untrusted MCP content array contains a declared image block.
pub fn contains_image(content: &[Value]) -> bool {
    content.iter().any(|value| {
        value
            .as_object()
            .is_some_and(|block| block.get("type").and_then(Value::as_str) == Some("image"))
    })
}

/// Narrow a declared MIME string to the durable image vocabulary.
pub fn image_media_type(value: &str) -> Option<ImageMediaType> {
    match value {
        "image/png" => Some(ImageMediaType::Png),
        "image/jpeg" => Some(ImageMediaType::Jpeg),
        "image/webp" => Some(ImageMediaType::WebP),
        "image/gif" => Some(ImageMediaType::Gif),
        _ => None,
    }
}

fn base64_value(byte: u8) -> Option<u32> {
    match byte {
        b'A'..=b'Z' => Some(u32::from(byte - b'A')),
        b'a'..=b'z' => Some(u32::from(byte - b'a') + 26),
        b'0'..=b'9' => Some(u32::from(byte - b'0') + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Decode already shape-validated base64 using standard 24-bit group semantics.
/// This local copy is intentional: the shared attachment helper belongs to
/// another migration lane and must not be edited here.
fn decode_base64(data: &str) -> Result<Vec<u8>, ()> {
    let mut out = Vec::with_capacity(data.len() / 4 * 3);
    for chunk in data.as_bytes().chunks(4) {
        let padding = chunk.iter().filter(|byte| **byte == b'=').count();
        let mut n = 0u32;
        for byte in &chunk[..4 - padding] {
            n = (n << 6) | base64_value(*byte).ok_or(())?;
        }
        n <<= padding * 6;
        out.push((n >> 16) as u8);
        if padding < 2 {
            out.push((n >> 8) as u8);
        }
        if padding < 1 {
            out.push(n as u8);
        }
    }
    Ok(out)
}

fn encode_base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn canonical_base64_shape(data: &str) -> bool {
    if data.len() % 4 != 0 {
        return false;
    }
    let bytes = data.as_bytes();
    for (index, chunk) in bytes.chunks(4).enumerate() {
        let last = (index + 1) * 4 == bytes.len();
        let padding = chunk.iter().filter(|byte| **byte == b'=').count();
        if padding > 0 {
            if !last || padding > 2 {
                return false;
            }
            if padding == 1 && chunk[3] != b'=' {
                return false;
            }
            if padding == 2 && !(chunk[2] == b'=' && chunk[3] == b'=') {
                return false;
            }
        }
        let data_len = 4 - padding;
        if chunk[..data_len]
            .iter()
            .any(|byte| !matches!(byte, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'+' | b'/'))
        {
            return false;
        }
    }
    true
}

/// Decode one projected image without accepting base64 aliases.
pub fn decode_image(block: &Map<String, Value>) -> Result<SaveImageAttachment, String> {
    let mime = block
        .get("mimeType")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let Some(media_type) = image_media_type(mime) else {
        return Err("the declared media type is not PNG, JPEG, WebP, or GIF".into());
    };
    let data = block
        .get("data")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !canonical_base64_shape(data) {
        return Err("the image data is not canonical base64".into());
    }
    let decoded = decode_base64(data).map_err(|()| "the image data is not canonical base64")?;
    if encode_base64(&decoded) != data {
        return Err("the image data is not canonical base64".into());
    }
    Ok(SaveImageAttachment {
        data: Bytes::from(decoded),
        media_type,
        name: None,
    })
}

/// Stable diagnostic text for an image block that was not admitted.
pub fn image_diagnostic(block: &McpContentBlock, reason: &str) -> String {
    let media_type = block.mime_type.as_deref().unwrap_or("unknown media type");
    format!(
        "[image unavailable: {media_type}; {reason}; raw image data remains available to programmatic callers]"
    )
}

/// Project ordered MCP blocks into the core content vocabulary.
pub fn project_content(
    mcp_content: &[Value],
    tool_name: &str,
    image: impl Fn(&McpContentBlock, usize) -> ContentBlock,
) -> Vec<ContentBlock> {
    let mut projected = Vec::new();
    let mut text: Vec<String> = Vec::new();
    fn flush_text(text: &mut Vec<String>, projected: &mut Vec<ContentBlock>) {
        if !text.is_empty() {
            projected.push(ContentBlock::text(
                text.drain(..).collect::<Vec<_>>().join("\n"),
            ));
        }
    }

    for (index, value) in mcp_content.iter().enumerate() {
        let Some(object) = value.as_object() else {
            text.push("[unsupported MCP content block: expected an object]".into());
            continue;
        };
        let block = McpContentBlock::from_value(object);
        match block.kind.as_str() {
            "text" => {
                if let Some(body) = block.text {
                    text.push(body);
                }
            }
            "image" => {
                flush_text(&mut text, &mut projected);
                projected.push(image(&block, index));
            }
            "resource_link" => {
                if block.name.is_none() || block.uri.is_none() {
                    text.push("[resource link unavailable: the MCP block is missing its name or URI]".into());
                } else {
                    text.push(format!(
                        "Resource link: {} ({})",
                        block.name.unwrap_or_default(),
                        block.uri.unwrap_or_default()
                    ));
                }
            }
            "audio" => text.push(format!(
                "[audio result unsupported: {}; raw audio data remains available to programmatic callers]",
                block.mime_type.as_deref().unwrap_or("unknown media type")
            )),
            "resource" => text.push(
                "[embedded resource unsupported; raw resource data remains available to programmatic callers]"
                    .into(),
            ),
            other => text.push(format!("[unsupported MCP content type: {other}]")),
        }
    }
    flush_text(&mut text, &mut projected);
    if !projected.is_empty() {
        projected
    } else {
        vec![ContentBlock::text(format!(
            "({tool_name} returned no model-visible content)"
        ))]
    }
}

fn default_image_projection(block: &McpContentBlock, _: usize) -> ContentBlock {
    ContentBlock::text(image_diagnostic(
        block,
        "this result was not admitted to durable model context",
    ))
}

/// Extract text from an MCP content array into one newline-joined string.
pub fn extract_text(mcp_content: &[Value], tool_name: &str) -> String {
    project_content(mcp_content, tool_name, default_image_projection)
        .iter()
        .filter_map(ContentBlock::as_text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Canonical MCP result exposed to programmatic callers without discarding protocol blocks.
pub type McpResult = Value;

struct PreparedProjection {
    value: Value,
    fallback: Vec<ContentBlock>,
    content: Vec<ContentBlock>,
}

type Projections = Arc<Mutex<HashMap<u64, PreparedProjection>>>;

fn number_bits_equal(left: &serde_json::Number, right: &serde_json::Number) -> bool {
    match (left.as_f64(), right.as_f64()) {
        (Some(a), Some(b)) => {
            if a == 0.0 && b == 0.0 {
                a.is_sign_negative() == b.is_sign_negative()
            } else {
                a == b
            }
        }
        _ => left == right,
    }
}

/// JavaScript deep-strict equality over lossless JSON, including JS numeric
/// equivalence across serde's integer/float representation split.
pub fn json_deep_strict_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::Number(a), Value::Number(b)) => number_bits_equal(a, b),
        (Value::String(a), Value::String(b)) => a == b,
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| json_deep_strict_equal(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, a)| b.get(key).is_some_and(|b| json_deep_strict_equal(a, b)))
        }
        _ => false,
    }
}

/// Build the canonical result schema and existing Native text projection.
pub fn create_output(raw_name: &str, structured_schema: Option<Value>) -> ToolOutputDefinition {
    let required = if structured_schema.is_some() {
        vec![json!("content"), json!("structuredContent")]
    } else {
        vec![json!("content")]
    };
    let schema = json!({
        "type":"object",
        "properties":{
            "content":{"type":"array","items":{},"description":"MCP content blocks in order. An image block is an Image when the program can read it; otherwise it is the raw MCP block."},
            "structuredContent":structured_schema.unwrap_or_else(|| json!({})),
        },
        "required":required,
        "additionalProperties":false,
    });
    let raw = raw_name.to_owned();
    ToolOutputDefinition {
        schema,
        render: Arc::new(move |_args, value| {
            let content = value
                .get("content")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            vec![ContentBlock::text(extract_text(&content, &raw))]
        }),
    }
}

/// Validate the MCP `CallToolResult` shape. The validator intentionally checks
/// required variant fields before any content reaches model or programmatic callers.
pub fn validate_call_tool_result(value: &Value) -> Result<(), Vec<String>> {
    let Some(object) = value.as_object() else {
        return Err(vec!["expected an object".into()]);
    };
    let mut issues = Vec::new();
    match object.get("content") {
        Some(Value::Array(content)) => {
            for (index, block) in content.iter().enumerate() {
                let valid = block.as_object().is_some_and(|object| {
                    let string = |key: &str| object.get(key).is_some_and(Value::is_string);
                    match object.get("type").and_then(Value::as_str) {
                        Some("text") => string("text"),
                        Some("image" | "audio") => string("mimeType") && string("data"),
                        Some("resource_link") => string("name") && string("uri"),
                        Some("resource") => object.get("resource").is_some_and(|resource| {
                            resource.get("uri").is_some_and(Value::is_string)
                                && (resource.get("text").is_some_and(Value::is_string)
                                    || resource.get("blob").is_some_and(Value::is_string))
                        }),
                        _ => false,
                    }
                });
                if !valid {
                    issues.push(format!("content[{index}] is not a valid MCP content block"));
                }
            }
        }
        _ => issues.push("content must be an array".into()),
    }
    if let Some(is_error) = object.get("isError")
        && !is_error.is_boolean()
    {
        issues.push("isError must be a boolean".into());
    }
    if issues.is_empty() {
        Ok(())
    } else {
        Err(issues)
    }
}

/// Resolve the active model route and durable store for an image-bearing result.
pub async fn resolve_image_admission(
    services: &ToolBridgeServices,
    exec: &ToolExecution,
) -> Result<Arc<dyn AttachmentStore>, String> {
    let Some(attachments) = services.attachments.clone() else {
        return Err("no attachment store is mounted".into());
    };
    let (routed, configured) = exec
        .agent
        .as_ref()
        .map_or((Default::default(), Default::default()), |agent| {
            (agent.routed_model(), agent.configured_model())
        });
    let provider = routed.provider.or(configured.provider);
    let model = routed.model.or(configured.model);
    let (Some(provider), Some(model)) = (provider, model) else {
        return Err("the current model route could not be resolved".into());
    };
    let Some(llm) = services.llm.clone() else {
        return Err("the current model route could not be resolved".into());
    };
    let info = llm
        .resolve_model_info(&provider, &model, &exec.signal)
        .await
        .map_err(|_| "the current model route could not be verified".to_owned())?;
    if info
        .input_modalities
        .as_ref()
        .is_none_or(|modalities| !modalities.iter().any(|entry| entry == "image"))
    {
        return Err(format!("model \"{model}\" does not declare image input"));
    }
    if exec.signal.is_cancelled() {
        return Err("the tool call was canceled before image storage".into());
    }
    Ok(attachments)
}

/// Decode, preflight, and durably save one result's ordered image batch.
pub async fn prepare_image_projection(
    services: &ToolBridgeServices,
    exec: &ToolExecution,
    content: &[Value],
    tool_name: &str,
) -> (
    Vec<ContentBlock>,
    Option<BTreeMap<usize, ImageAttachmentRef>>,
) {
    let mut decoded = Vec::new();
    let mut validation_errors = BTreeMap::new();
    let mut image_indexes = Vec::new();
    for (index, value) in content.iter().enumerate() {
        let Some(object) = value.as_object() else {
            continue;
        };
        if object.get("type").and_then(Value::as_str) != Some("image") {
            continue;
        }
        image_indexes.push(index);
        match decode_image(object) {
            Ok(image) => decoded.push(image),
            Err(error) => {
                validation_errors.insert(index, error);
            }
        }
    }
    if !validation_errors.is_empty() {
        return (
            project_content(content, tool_name, |block, index| {
                let reason = validation_errors
                    .get(&index)
                    .cloned()
                    .unwrap_or_else(|| "another image in the same result was invalid".into());
                ContentBlock::text(image_diagnostic(block, &reason))
            }),
            None,
        );
    }

    let attachments = match resolve_image_admission(services, exec).await {
        Ok(attachments) => attachments,
        Err(reason) => {
            return (
                project_content(content, tool_name, |block, _| {
                    ContentBlock::text(image_diagnostic(block, &reason))
                }),
                None,
            );
        }
    };

    match attachments.save_images(decoded).await {
        Ok(refs) => {
            let by_index = image_indexes
                .into_iter()
                .zip(refs)
                .collect::<BTreeMap<_, _>>();
            let projection_map = by_index.clone();
            (
                project_content(content, tool_name, move |_block, index| {
                    ContentBlock::Image {
                        attachment: projection_map
                            .get(&index)
                            .cloned()
                            .expect("image index was decoded"),
                    }
                }),
                Some(by_index),
            )
        }
        Err(error) => {
            let reason = if is_image_admission_error_code(error.code) {
                format!("image admission rejected the result: {}", error.message)
            } else {
                "durable image storage rejected the result".to_owned()
            };
            (
                project_content(content, tool_name, |block, _| {
                    ContentBlock::text(image_diagnostic(block, &reason))
                }),
                None,
            )
        }
    }
}

/// Callback obtaining one raw MCP protocol result.
pub type RawToolCall = Arc<
    dyn Fn(Map<String, Value>, ToolExecution) -> super::tool_runtime::BoxToolFuture + Send + Sync,
>;

/// One upstream MCP tool and the callback that obtains its raw protocol result.
pub struct McpToolDefinitionOptions {
    pub name: String,
    pub raw_name: String,
    pub description: String,
    pub input_schema: Value,
    pub output_schema: Option<Value>,
    pub task_required: bool,
    pub call: RawToolCall,
}

/// Adapt an upstream MCP tool to canonical values and durable image content.
pub fn create_mcp_tool_definition(
    services: ToolBridgeServices,
    options: McpToolDefinitionOptions,
) -> ToolDefinition {
    let projections: Projections = Arc::new(Mutex::new(HashMap::new()));
    let execute = create_executor(services, &options, projections.clone());
    let output = create_output(
        &options.raw_name,
        supported_output_schema(options.output_schema.as_ref()),
    );
    ToolDefinition::new(
        options.name.clone(),
        options.description.clone(),
        options.input_schema.clone(),
        output,
        execute,
        Some(Arc::new(move |exec, result| {
            let mut guard = projections.lock().expect("MCP projections poisoned");
            let projection = guard.remove(&exec.token)?;
            drop(guard);
            if result.is_error {
                return None;
            }
            if !json_deep_strict_equal(&result.value, &projection.value) {
                return None;
            }
            if result.content != projection.fallback {
                return None;
            }
            Some(projection.content)
        })),
    )
}

fn create_executor(
    services: ToolBridgeServices,
    options: &McpToolDefinitionOptions,
    projections: Projections,
) -> super::tool_runtime::ExecuteFn {
    let raw_name = options.raw_name.clone();
    let task_required = options.task_required;
    let call = options.call.clone();
    Arc::new(move |args, exec| {
        let services = services.clone();
        let raw_name = raw_name.clone();
        let call = call.clone();
        let projections = projections.clone();
        Box::pin(async move {
            if task_required {
                return Err(McpToolError::new(
                    format!(
                        "Tool \"{raw_name}\" requires task-based execution, which this bridge does not support"
                    ),
                    McpToolErrorCode::UnsupportedTaskExecution,
                )
                .into());
            }
            let args_obj = match args {
                Value::Object(object) => object,
                _ => Map::new(),
            };
            let raw = call(args_obj, exec.clone()).await?;
            if let Err(issues) = validate_call_tool_result(&raw) {
                return Err(McpToolError::new(
                    format!(
                        "Tool \"{raw_name}\" returned an invalid MCP result: {}",
                        issues.join("; ")
                    ),
                    McpToolErrorCode::InvalidResult,
                )
                .into());
            }
            let content = raw
                .get("content")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let text = extract_text(&content, &raw_name);
            if raw.get("isError").and_then(Value::as_bool) == Some(true) {
                return Err(McpToolError::new(text, McpToolErrorCode::ToolError).into());
            }
            let mut value = Map::new();
            value.insert("content".into(), Value::Array(content.clone()));
            if let Some(structured) = raw.get("structuredContent") {
                value.insert("structuredContent".into(), structured.clone());
            }
            let value = Value::Object(value);
            if !contains_image(&content) {
                return Ok(value);
            }
            let fallback = vec![ContentBlock::text(extract_text(&content, &raw_name))];
            let (projected, attachments) =
                prepare_image_projection(&services, &exec, &content, &raw_name).await;
            let admitted = if let Some(attachments) = attachments {
                let admitted_content = content
                    .iter()
                    .enumerate()
                    .map(|(index, block)| {
                        let Some(reference) = attachments.get(&index) else {
                            return block.clone();
                        };
                        let Some(object) = block.as_object() else {
                            return block.clone();
                        };
                        let mut object = object.clone();
                        object.insert(
                            "attachment".into(),
                            serde_json::to_value(reference).unwrap_or(Value::Null),
                        );
                        Value::Object(object)
                    })
                    .collect::<Vec<_>>();
                let mut admitted = value
                    .as_object()
                    .expect("canonical MCP result object")
                    .clone();
                admitted.insert("content".into(), Value::Array(admitted_content));
                Value::Object(admitted)
            } else {
                value
            };
            projections
                .lock()
                .expect("MCP projections poisoned")
                .insert(
                    exec.token,
                    PreparedProjection {
                        value: admitted.clone(),
                        fallback,
                        content: projected,
                    },
                );
            Ok(admitted)
        })
    })
}

fn combined_signal(left: &CancellationToken, right: &CancellationToken) -> CancellationToken {
    let combined = CancellationToken::new();
    if left.is_cancelled() || right.is_cancelled() {
        combined.cancel();
        return combined;
    }
    let task = {
        let combined = combined.clone();
        let left = left.clone();
        let right = right.clone();
        async move {
            tokio::select! {
                () = left.cancelled() => combined.cancel(),
                () = right.cancelled() => combined.cancel(),
            }
        }
    };
    tokio::spawn(task);
    combined
}

/// Errors tool sync can surface before or during registry commit.
#[derive(Debug)]
pub enum ToolSyncError {
    Message(String),
    Registration(McpLocalError),
}

impl std::fmt::Display for ToolSyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Message(message) => f.write_str(message),
            Self::Registration(error) => std::fmt::Display::fmt(error, f),
        }
    }
}
impl std::error::Error for ToolSyncError {}

/// Sync the MCP server's tool list into the harness ToolRuntime in fetch-then-commit order.
pub async fn sync_tools(
    client: Arc<dyn McpToolClient>,
    registry: Arc<dyn ToolRegistryFacade>,
    logger: Arc<dyn McpLogger>,
    services: ToolBridgeServices,
    opts: Arc<ToolBridgeOptions>,
    mut previous: ToolDisposers,
    eligible: impl Fn() -> bool,
) -> Result<ToolDisposers, ToolSyncError> {
    let mut definitions: Vec<(String, String, ToolDefinition)> = Vec::new();
    let response = if client.offers_tools() {
        client
            .list_tools(&opts.signal)
            .await
            .map_err(|error| ToolSyncError::Message(error.detail))?
    } else {
        Vec::new()
    };
    let mut public_names = std::collections::HashSet::new();
    for tool in response {
        let public_name = public_tool_name(&opts.server_name, &tool.name);
        if !public_names.insert(public_name.clone()) {
            return Err(ToolSyncError::Message(format!(
                "mcp-client({}): server listed tool \"{}\" more than once — invalid tool list",
                opts.server_name, tool.name
            )));
        }
        if opts
            .loader
            .as_ref()
            .is_some_and(|loader| loader.name() == public_name)
        {
            logger.warn(&format!(
                "mcp-client({}): server tool \"{}\" is not offered because its name is the on-demand loader's",
                opts.server_name, tool.name
            ));
            continue;
        }
        let output_check = compile_output_check(&tool).map(Arc::new);
        let invalid_result = {
            let raw = tool.name.clone();
            let opts = opts.clone();
            move |reason: &str| {
                let message = format!("Tool \"{raw}\" returned an invalid MCP result: {reason}");
                McpToolError::new(
                    opts.redact
                        .as_ref()
                        .map_or(message.clone(), |redact| redact(&message)),
                    McpToolErrorCode::InvalidResult,
                )
            }
        };
        let client = client.clone();
        let opts_for_call = opts.clone();
        let raw_name = tool.name.clone();
        let call = Arc::new(move |args: Map<String, Value>, execution: ToolExecution| {
            let client = client.clone();
            let opts = opts_for_call.clone();
            let raw_name = raw_name.clone();
            let output_check = output_check.clone();
            let invalid_result = invalid_result.clone();
            Box::pin(async move {
                if opts.signal.is_cancelled() {
                    return Err(McpToolError::new(
                        format!("mcp-client({}): server is disconnected", opts.server_name),
                        McpToolErrorCode::ServerUnavailable,
                    )
                    .into());
                }
                if let Some(check) = output_check.as_deref()
                    && let OutputCheck::CompileError(error) = check
                {
                    return Err(invalid_result(&format!(
                        "its output schema cannot be compiled: {error}"
                    ))
                    .into());
                }
                let combined = combined_signal(&execution.signal, &opts.signal);
                let result = client
                    .call_tool(
                        &raw_name,
                        args,
                        &combined,
                        Duration::from_millis(opts.tool_call_timeout_ms),
                    )
                    .await;
                let mut result = match result {
                    Ok(result) => result,
                    Err(error) => {
                        if execution.signal.is_cancelled() || opts.signal.is_cancelled() {
                            return Err(ToolExecutionError::Aborted);
                        }
                        let redacted = opts.redact.as_ref().map(|redact| {
                            let redact = redact.clone();
                            move |text: &str| redact(text)
                        });
                        return Err(mcp_request_error(
                            &error.detail,
                            &format!("tool \"{raw_name}\""),
                            error.code,
                            redacted
                                .as_ref()
                                .map(|redact| redact as &dyn Fn(&str) -> String),
                        )
                        .into());
                    }
                };
                if result.get("isError").and_then(Value::as_bool) != Some(true) {
                    if let Some(check) = output_check.as_deref() {
                        let structured = result.get("structuredContent");
                        if let Some(failure) = check.check(structured) {
                            return Err(invalid_result(&failure).into());
                        }
                    }
                    return Ok(result);
                }
                if let Some(redact) = opts.redact.as_ref() {
                    let content = result
                        .get("content")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let text = redact(&extract_text(&content, &raw_name));
                    result = json!({"isError":true,"content":[{"type":"text","text":text}]});
                }
                Ok(result)
            }) as super::tool_runtime::BoxToolFuture
        });
        let definition = create_mcp_tool_definition(
            services.clone(),
            McpToolDefinitionOptions {
                name: public_name.clone(),
                raw_name: tool.name.clone(),
                description: tool.description.clone(),
                input_schema: tool.input_schema.clone(),
                output_schema: tool.output_schema.clone(),
                task_required: tool.task_required,
                call,
            },
        );
        definitions.push((public_name, tool.name, definition));
    }

    if !eligible() {
        return Ok(previous);
    }
    for disposer in previous.values() {
        disposer();
    }
    previous.clear();
    let mut disposers = ToolDisposers::new();
    let result = if let Some(loader) = opts.loader.as_ref() {
        let offered = definitions
            .iter()
            .map(|(_, raw, definition)| (raw.clone(), definition.clone()))
            .collect::<BTreeMap<_, _>>();
        loader.publish(offered).map(|disposer| {
            disposers.insert(loader.name().to_owned(), disposer);
        })
    } else {
        let mut outcome = Ok(());
        for (public_name, _, definition) in &definitions {
            match registry.register(definition.clone()) {
                Ok(disposer) => disposers.insert(public_name.clone(), disposer),
                Err(error) => {
                    outcome = Err(error);
                    break;
                }
            }
        }
        outcome.map(|()| ())
    };
    if let Err(error) = result {
        for disposer in disposers.values() {
            disposer();
        }
        logger.error(&format!(
            "mcp-client({}): tool registration failed, no tools registered: {}",
            opts.server_name, error
        ));
        return Err(ToolSyncError::Registration(tool_registration_error()));
    }
    Ok(disposers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_names_are_verbatim_and_lossy_names_are_hashed_utf16_exactly() {
        assert_eq!(public_tool_name("srv", "echo"), "mcp__srv__echo");
        assert!(public_tool_name("srv", "a b/c").len() <= 64);
        assert_ne!(
            public_tool_name("srv", "a b/c"),
            public_tool_name("srv", "a b/d")
        );
        assert!(public_tool_name("srv", "💣").contains("__"));
    }

    #[test]
    fn content_projection_coalesces_text_and_reports_unknown_blocks() {
        let projected = project_content(
            &[
                json!({"type":"text","text":"a"}),
                json!({"type":"text","text":"b"}),
                json!(42),
                json!({"type":"resource_link","name":"n","uri":"u"}),
            ],
            "tool",
            default_image_projection,
        );
        assert_eq!(
            projected,
            vec![ContentBlock::text(
                "a\nb\n[unsupported MCP content block: expected an object]\nResource link: n (u)"
            )]
        );
    }

    #[test]
    fn empty_content_gets_the_exact_fallback() {
        assert_eq!(
            extract_text(&[], "echo"),
            "(echo returned no model-visible content)"
        );
    }

    #[test]
    fn base64_roundtrip_must_be_canonical() {
        assert!(canonical_base64_shape("Zm9v"));
        assert!(!canonical_base64_shape("Zm9v\n"));
        assert!(
            decode_image(
                &json!({"type":"image","mimeType":"image/png","data":"Zm9v"})
                    .as_object()
                    .unwrap()
            )
            .is_ok()
        );
    }

    #[test]
    fn json_numbers_compare_like_javascript_numbers() {
        assert!(json_deep_strict_equal(&json!(1), &json!(1.0)));
        assert!(!json_deep_strict_equal(&json!({"a":1}), &json!({"a":2})));
    }
}
