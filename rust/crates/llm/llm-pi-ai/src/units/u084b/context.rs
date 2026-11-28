//! Harness request-history conversion into pi-ai's Context vocabulary.

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use dsh_llm_llm::units::u085a::{
    ContentBlock, GenerateOptions, ImageBudgetRepresentation, LlmError, LlmImageRequestBudget,
    Message, RequestImageAttachment, RequestMessage, ToolCallId, content_has_image,
    extract_text_content, offloaded_image_text, project_offloaded_images,
    request_image_budget_failure, request_image_handle_text, unique_request_image_refs,
};

use crate::units::u084c::pi::{PiContext, PiMessage};
use crate::units::u084c::prefix_binding::PrefixDigests;
use crate::units::u084c::replay::{HarnessAssistantMessage, to_pi_assistant};

use super::config::{DEFAULT_REQUEST_IMAGE_MAX_BYTES, DEFAULT_REQUEST_IMAGE_PIXEL_BUDGET};

fn text_block_values(content: &[ContentBlock]) -> Vec<Value> {
    content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } if !text.is_empty() => {
                Some(json!({"type":"text","text":text}))
            }
            _ => None,
        })
        .collect()
}

/// Pre-join system text with blank lines because pi-ai joins separate blocks
/// with single newlines.
pub fn system_text(content: &[ContentBlock]) -> String {
    extract_text_content(content, "\n\n", true)
}

/// Recover the pi-ai toolResult message for one harness tool-role message.
pub fn tool_result_of(
    tool_call_id: &str,
    is_error: Option<bool>,
    tool_names: &HashMap<ToolCallId, String>,
    content: Vec<Value>,
) -> PiMessage {
    PiMessage::ToolResult {
        tool_call_id: tool_call_id.into(),
        tool_name: tool_names
            .get(tool_call_id)
            .cloned()
            .unwrap_or_else(|| "unknown".into()),
        content: if content.is_empty() {
            vec![json!({"type":"text","text":"(no output)"})]
        } else {
            content
        },
        is_error: is_error.unwrap_or(false),
        timestamp: 0.0,
    }
}

/// Reject misplaced tool-change blocks and unsupported image roles before
/// replay or image offloading.
pub fn assert_supported_history(messages: &[RequestMessage]) -> Result<(), LlmError> {
    for message in messages {
        let content = message.content();
        if message.role() != "developer"
            && content.iter().any(|block| {
                matches!(
                    block,
                    ContentBlock::ToolAddition { .. } | ContentBlock::ToolRemoval { .. }
                )
            })
        {
            return Err(LlmError::new(
                "Tool-change blocks require developer role",
                "UNSUPPORTED_CONTENT",
            ));
        }
        if message.role() != "user" && message.role() != "tool" && content_has_image(content) {
            return Err(LlmError::new(
                format!(
                    "pi-ai cannot represent an image in an in-history {} message",
                    message.role()
                ),
                "UNSUPPORTED_CONTENT",
            ));
        }
        if message.role() == "system"
            && content
                .iter()
                .any(|block| !matches!(block, ContentBlock::Text { .. }))
        {
            return Err(LlmError::new(
                "pi-ai cannot represent non-text system messages",
                "UNSUPPORTED_CONTENT",
            ));
        }
    }
    Ok(())
}

pub type ImageAccessResolver =
    Arc<dyn Fn(&dsh_llm_llm::units::u085a::ImageAttachmentRef) -> Option<String> + Send + Sync>;

fn user_content(
    blocks: &[ContentBlock],
    request_images: &HashMap<String, RequestImageAttachment>,
    resolve_image_access: &ImageAccessResolver,
) -> Result<Vec<Value>, LlmError> {
    let mut content = Vec::new();
    for block in blocks {
        match block {
            ContentBlock::Text { text } if !text.is_empty() => {
                content.push(json!({"type":"text","text":text}));
            }
            ContentBlock::Image {
                attachment,
                offloaded,
            } if *offloaded != Some(true) => {
                let Some(version) = request_images.get(attachment.attachment_id.as_str()) else {
                    return Err(LlmError::new(
                        format!(
                            "pi-ai request image attachment \"{}\" was not materialized",
                            attachment.attachment_id
                        ),
                        "INVALID_REQUEST",
                    ));
                };
                content.push(json!({
                    "type":"text",
                    "text": request_image_handle_text(
                        attachment,
                        version.width,
                        version.height,
                        resolve_image_access(attachment).as_deref(),
                    ),
                }));
                if version.data.is_empty() {
                    return Err(LlmError::new(
                        format!(
                            "pi-ai request image attachment \"{}\" has no encoded bytes",
                            attachment.attachment_id
                        ),
                        "INVALID_REQUEST",
                    ));
                }
                let data = base64::Engine::encode(
                    &base64::engine::general_purpose::STANDARD,
                    &version.data,
                );
                content.push(
                    json!({"type":"image","data":data,"mimeType":version.media_type.as_str()}),
                );
            }
            _ => {}
        }
    }
    Ok(content)
}

/// Convert a projected declaration without its harness-owned activation marker.
pub fn pi_tool(tool: &dsh_llm_llm::units::u085a::ToolSchema) -> Value {
    json!({
        "name": tool.name,
        "description": tool.description,
        "parameters": tool.parameters,
    })
}

pub fn tools_of(options: &GenerateOptions) -> Option<Vec<Value>> {
    options.tools.as_ref().map(|tools| {
        tools
            .iter()
            .filter(|tool| tool.defer_loading != Some(true))
            .map(pi_tool)
            .collect()
    })
}

/// The request split into pi-ai's initial systemPrompt slot and convertible history.
pub struct SystemPromptSplit<'a> {
    pub system_prompt: Option<String>,
    pub messages: &'a [RequestMessage],
}

/// Combine request-level text and leading system history into the initial prompt.
pub fn split_system_prompt(options: &GenerateOptions) -> SystemPromptSplit<'_> {
    let mut text = Vec::new();
    if let Some(system) = &options.system {
        if !system.is_empty() {
            text.push(system.clone());
        }
    }
    let mut end = 0usize;
    for message in &options.messages {
        if message.role() != "system" {
            break;
        }
        let system = system_text(message.content());
        if !system.is_empty() {
            text.push(system);
        }
        end += 1;
    }
    let system_prompt = (!text.is_empty()).then(|| text.join("\n\n"));
    SystemPromptSplit {
        system_prompt,
        messages: &options.messages[end..],
    }
}

/// Assemble the request-level pi-ai context envelope shared by both paths.
pub fn pi_context(
    system_prompt: Option<String>,
    options: &GenerateOptions,
    messages: Vec<PiMessage>,
) -> PiContext {
    let tools = tools_of(options).filter(|tools| !tools.is_empty());
    PiContext {
        system_prompt,
        messages,
        tools,
    }
}

/// Keep one developer event in one system update, resolving projected tool declarations.
pub fn append_developer(
    message: &Message,
    options: &GenerateOptions,
    messages: &mut Vec<PiMessage>,
) -> Result<(), LlmError> {
    let Message::Developer { content, .. } = message else {
        return Ok(());
    };
    let text = system_text(content);
    let mut tools_added = Vec::new();
    let mut tools_removed = Vec::new();
    for block in content {
        match block {
            ContentBlock::Text { .. } => {}
            ContentBlock::ToolAddition { tool_name } => {
                let tool = options
                    .tools
                    .as_ref()
                    .and_then(|tools| tools.iter().find(|tool| tool.name == *tool_name));
                let Some(tool) = tool else {
                    return Err(LlmError::new(
                        format!("pi-ai tool update references undeclared tool \"{tool_name}\""),
                        "INVALID_REQUEST",
                    ));
                };
                tools_added.push(pi_tool(tool));
            }
            ContentBlock::ToolRemoval { tool_name } => {
                tools_removed.push(json!({"name":tool_name}))
            }
            other => {
                let kind = match other {
                    ContentBlock::Reasoning { .. } => "reasoning",
                    ContentBlock::Image { .. } => "image",
                    ContentBlock::File { .. } => "file",
                    ContentBlock::ToolCall { .. } => "tool-call",
                    ContentBlock::ToolAddition { .. } => "tool-addition",
                    ContentBlock::ToolRemoval { .. } => "tool-removal",
                    ContentBlock::Text { .. } => "text",
                    ContentBlock::Other(value) => {
                        value.get("type").and_then(Value::as_str).unwrap_or("other")
                    }
                };
                return Err(LlmError::new(
                    format!("pi-ai cannot represent developer content {kind}"),
                    "UNSUPPORTED_CONTENT",
                ));
            }
        }
    }
    if text.is_empty() && tools_added.is_empty() && tools_removed.is_empty() {
        return Ok(());
    }
    messages.push(PiMessage::System {
        content: Value::String(text),
        tools_added: (!tools_added.is_empty()).then_some(tools_added),
        tools_removed: (!tools_removed.is_empty()).then_some(tools_removed),
        timestamp: 0.0,
    });
    Ok(())
}

pub fn append_assistant(
    message: &Message,
    messages: &mut Vec<PiMessage>,
    tool_names: &mut HashMap<ToolCallId, String>,
    on_replay_degrade: &mut dyn FnMut(&str),
    prefix_digests: Option<&mut PrefixDigests>,
) -> Result<(), LlmError> {
    let Some(harness) = HarnessAssistantMessage::from_message(message) else {
        return Err(LlmError::new(
            "pi-ai assistant history requires model source metadata",
            "INVALID_REQUEST",
        ));
    };
    let assistant = to_pi_assistant(
        &harness,
        Some(|reason: &str| on_replay_degrade(reason)),
        prefix_digests,
    )?;
    for block in &assistant.content {
        if let crate::units::u084c::pi::PiAssistantContent::ToolCall { id, name, .. } = block {
            tool_names.insert(id.clone(), name.clone());
        }
    }
    messages.push(PiMessage::Assistant(assistant));
    Ok(())
}

/// Append shared system, developer, and assistant roles; true when consumed.
pub fn append_shared_history(
    message: &RequestMessage,
    options: &GenerateOptions,
    messages: &mut Vec<PiMessage>,
    tool_names: &mut HashMap<ToolCallId, String>,
    supports_mid_convo_system_messages: bool,
    on_replay_degrade: &mut dyn FnMut(&str),
    mut prefix_digests: Option<&mut PrefixDigests>,
) -> Result<bool, LlmError> {
    let RequestMessage::Message(durable) = message else {
        return Ok(false);
    };
    match durable {
        Message::Developer { .. } => {
            append_developer(durable, options, messages)?;
            Ok(true)
        }
        Message::System { content, .. } => {
            let content = system_text(content);
            if !content.is_empty() {
                if supports_mid_convo_system_messages {
                    messages.push(PiMessage::System {
                        content: Value::String(content),
                        tools_added: None,
                        tools_removed: None,
                        timestamp: 0.0,
                    });
                } else {
                    let reminder = content.replace("</system-reminder>", "<\\/system-reminder>");
                    messages.push(PiMessage::User {
                        content: Value::String(format!(
                            "<system-reminder>\n{reminder}\n</system-reminder>"
                        )),
                        timestamp: 0.0,
                    });
                }
            }
            Ok(true)
        }
        Message::Assistant { .. } => {
            append_assistant(
                durable,
                messages,
                tool_names,
                on_replay_degrade,
                prefix_digests.as_deref_mut(),
            )?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn durable_message(message: &RequestMessage) -> Option<&Message> {
    match message {
        RequestMessage::Message(message) => Some(message),
        _ => None,
    }
}

fn append_plain_message(
    message: &RequestMessage,
    options: &GenerateOptions,
    messages: &mut Vec<PiMessage>,
    tool_names: &mut HashMap<ToolCallId, String>,
    supports_mid_convo_system_messages: bool,
    on_replay_degrade: &mut dyn FnMut(&str),
    prefix_digests: Option<&mut PrefixDigests>,
) -> Result<bool, LlmError> {
    append_shared_history(
        message,
        options,
        messages,
        tool_names,
        supports_mid_convo_system_messages,
        on_replay_degrade,
        prefix_digests,
    )
}

fn text_only_context(
    options: &GenerateOptions,
    supports_mid_convo_system_messages: bool,
    mut on_replay_degrade: impl FnMut(&str),
    mut prefix_digests: Option<&mut PrefixDigests>,
) -> Result<PiContext, LlmError> {
    assert_supported_history(&options.messages)?;
    let split = split_system_prompt(options);
    let mut tool_names = HashMap::new();
    let mut messages = Vec::new();
    for message in split.messages {
        if content_has_image(message.content()) {
            return Err(LlmError::new(
                "pi-ai image conversion requires the durable attachment service",
                "UNSUPPORTED_CONTENT",
            ));
        }
        if append_plain_message(
            message,
            options,
            &mut messages,
            &mut tool_names,
            supports_mid_convo_system_messages,
            &mut on_replay_degrade,
            prefix_digests.as_deref_mut(),
        )? {
            continue;
        }
        if message.role() == "tool" {
            if let Some(Message::Tool {
                tool_call_id,
                is_error,
                content,
                ..
            }) = durable_message(message)
            {
                messages.push(tool_result_of(
                    tool_call_id,
                    *is_error,
                    &tool_names,
                    text_block_values(content),
                ));
            }
            continue;
        }
        messages.push(PiMessage::User {
            content: Value::Array(text_block_values(message.content())),
            timestamp: 0.0,
        });
    }
    Ok(pi_context(split.system_prompt, options, messages))
}

/// Per-route budgets from which each request image target is derived.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PiImageRequestBudget {
    pub max_pixels: u64,
    #[serde(skip_serializing_if = "Option::is_none", rename = "maxWidth")]
    pub max_width: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "maxHeight")]
    pub max_height: Option<u64>,
    #[serde(rename = "maxImageBytes")]
    pub max_image_bytes: u64,
}

/// Deterministic request target for one image version.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ImageRequestTarget {
    pub width: u32,
    pub height: u32,
    #[serde(rename = "maxImageBytes")]
    pub max_image_bytes: u64,
    #[serde(rename = "imageTargetBytes")]
    pub image_target_bytes: u64,
}

/// Aspect-preserving inward-rounded dimensions within total-pixel and edge caps.
pub fn request_image_dimensions(
    width: u32,
    height: u32,
    max_pixels: u64,
    max_width: Option<u64>,
    max_height: Option<u64>,
) -> (u32, u32) {
    let width64 = width as f64;
    let height64 = height as f64;
    let scale = 1.0f64
        .min((max_pixels as f64 / (width64 * height64)).sqrt())
        .min(max_width.unwrap_or(u64::MAX) as f64 / width64)
        .min(max_height.unwrap_or(u64::MAX) as f64 / height64);
    if scale == 1.0 {
        return (width, height);
    }
    if width >= height {
        let mut projected_width = ((width64 * scale).floor() as u32).max(1);
        let mut projected_height =
            (((projected_width as f64) * height64 / width64).round() as u32).max(1);
        while (projected_width as u64) * (projected_height as u64) > max_pixels
            && projected_width > 1
        {
            projected_width -= 1;
            projected_height =
                (((projected_width as f64) * height64 / width64).round() as u32).max(1);
        }
        (projected_width, projected_height)
    } else {
        let mut projected_height = ((height64 * scale).floor() as u32).max(1);
        let mut projected_width =
            (((projected_height as f64) * width64 / height64).round() as u32).max(1);
        while (projected_width as u64) * (projected_height as u64) > max_pixels
            && projected_height > 1
        {
            projected_height -= 1;
            projected_width =
                (((projected_height as f64) * width64 / height64).round() as u32).max(1);
        }
        (projected_width, projected_height)
    }
}

/// Resolve the request target for one source under route budgets.
pub fn request_image_target(
    reference: &dsh_llm_llm::units::u085a::ImageAttachmentRef,
    budget: PiImageRequestBudget,
) -> ImageRequestTarget {
    let (width, height) = request_image_dimensions(
        reference.width,
        reference.height,
        budget.max_pixels,
        budget.max_width,
        budget.max_height,
    );
    ImageRequestTarget {
        width,
        height,
        max_image_bytes: budget.max_image_bytes,
        image_target_bytes: budget.max_image_bytes,
    }
}

/// Attachment-store seam needed by deterministic image conversion. It mirrors
/// the one method pi-ai context conversion consumes while keeping ownership of
/// the real attachment service outside this crate boundary.
pub trait PiAttachmentStore: Send + Sync {
    fn read_image_request<'a>(
        &'a self,
        reference: &'a dsh_llm_llm::units::u085a::ImageAttachmentRef,
        target: ImageRequestTarget,
        signal: Option<CancellationToken>,
    ) -> Pin<Box<dyn Future<Output = Result<RequestImageAttachment, LlmError>> + Send + 'a>>;
}

/// Inputs that bind deterministic request images to one current tool execution world.
#[derive(Clone)]
pub struct PiImageRequestContext {
    pub attachments: Arc<dyn PiAttachmentStore>,
    pub resolve_image_access: ImageAccessResolver,
    pub max_request_image_bytes: Option<u64>,
    pub max_request_images: Option<u64>,
    pub image_offload_count_quantum: Option<u64>,
    pub request_image_policy: Option<PiImageRequestBudget>,
}

/// Convert text-only Harness history synchronously to a pi-ai context.
pub fn to_pi_context(
    options: &GenerateOptions,
    supports_mid_convo_system_messages: bool,
    on_replay_degrade: impl FnMut(&str),
    prefix_digests: Option<&mut PrefixDigests>,
) -> Result<PiContext, LlmError> {
    text_only_context(
        options,
        supports_mid_convo_system_messages,
        on_replay_degrade,
        prefix_digests,
    )
}

/// Convert Harness history while resolving durable images. Retained image
/// budget overflow raises `IMAGE_OFFLOAD_REQUIRED` with the exact number of
/// oldest occurrences still requiring offload.
pub async fn to_pi_context_with_images(
    options: &GenerateOptions,
    images: PiImageRequestContext,
    supports_mid_convo_system_messages: bool,
    mut on_replay_degrade: impl FnMut(&str),
    mut prefix_digests: Option<&mut PrefixDigests>,
) -> Result<PiContext, LlmError> {
    let policy = images.request_image_policy.unwrap_or(PiImageRequestBudget {
        max_pixels: DEFAULT_REQUEST_IMAGE_PIXEL_BUDGET,
        max_width: None,
        max_height: None,
        max_image_bytes: DEFAULT_REQUEST_IMAGE_MAX_BYTES,
    });
    assert_supported_history(&options.messages)?;
    let split = split_system_prompt(options);
    let refs = unique_request_image_refs(split.messages);
    let mut request_images = HashMap::new();
    for reference in refs {
        let version = images
            .attachments
            .read_image_request(
                &reference,
                request_image_target(&reference, policy),
                options.signal.clone(),
            )
            .await?;
        request_images.insert(reference.attachment_id.to_string(), version);
    }
    let budget = LlmImageRequestBudget {
        representation: ImageBudgetRepresentation::Base64,
        max_bytes: images.max_request_image_bytes,
        max_images: images.max_request_images,
        byte_quantum: None,
        count_quantum: images.image_offload_count_quantum,
    };
    if let Some(failure) = request_image_budget_failure(
        split.messages,
        &request_images,
        &budget,
        "pi-ai request images exceed the route image budget",
    ) {
        return Err(LlmError::with_failure(failure));
    }
    let exact_messages = project_offloaded_images(split.messages, |reference| {
        offloaded_image_text(
            reference,
            (images.resolve_image_access)(reference).as_deref(),
        )
    });
    let mut tool_names = HashMap::new();
    let mut messages = Vec::new();
    for message in &exact_messages {
        if append_plain_message(
            message,
            options,
            &mut messages,
            &mut tool_names,
            supports_mid_convo_system_messages,
            &mut on_replay_degrade,
            prefix_digests.as_deref_mut(),
        )? {
            continue;
        }
        if message.role() == "tool" {
            if let Some(Message::Tool {
                tool_call_id,
                is_error,
                content,
                ..
            }) = durable_message(message)
            {
                let content = user_content(content, &request_images, &images.resolve_image_access)?;
                messages.push(tool_result_of(
                    tool_call_id,
                    *is_error,
                    &tool_names,
                    content,
                ));
            }
            continue;
        }
        let content = user_content(
            message.content(),
            &request_images,
            &images.resolve_image_access,
        )?;
        messages.push(PiMessage::User {
            content: Value::Array(content),
            timestamp: 0.0,
        });
    }
    Ok(pi_context(split.system_prompt, options, messages))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_llm_llm::units::u085a::{MessageSource, ToolSchema};

    fn user_input(text: &str) -> RequestMessage {
        RequestMessage::UserInput(dsh_llm_llm::units::u085a::RequestUserInput {
            role: "user".into(),
            content: vec![ContentBlock::Text { text: text.into() }],
        })
    }

    fn options(messages: Vec<RequestMessage>) -> GenerateOptions {
        GenerateOptions {
            provider: "p".into(),
            model: "m".into(),
            reasoning_effort: None,
            messages,
            system: None,
            tools: None,
            tool_history: None,
            temperature: None,
            max_tokens: None,
            stop: None,
            signal: None,
            session_id: None,
            purpose: None,
        }
    }

    #[test]
    fn leading_system_messages_join_initial_prompt() {
        let system = Message::System {
            id: "s".into(),
            content: vec![ContentBlock::Text {
                text: " durable ".into(),
            }],
            source: MessageSource::SystemPrompt {
                complete: None,
                reset: None,
                sections: None,
            },
        };
        let mut opts = options(vec![RequestMessage::Message(system), user_input("hi")]);
        opts.system = Some("oneshot".into());
        let context = to_pi_context(&opts, false, |_| {}, None).unwrap();
        assert_eq!(context.system_prompt.as_deref(), Some("oneshot\n\ndurable"));
        assert_eq!(context.messages.len(), 1);
    }

    #[test]
    fn later_system_becomes_system_reminder_without_native_support() {
        let system = Message::System {
            id: "s".into(),
            content: vec![ContentBlock::Text {
                text: "changed </system-reminder>".into(),
            }],
            source: MessageSource::SystemPrompt {
                complete: None,
                reset: None,
                sections: None,
            },
        };
        let opts = options(vec![user_input("hi"), RequestMessage::Message(system)]);
        let context = to_pi_context(&opts, false, |_| {}, None).unwrap();
        let PiMessage::User { content, .. } = &context.messages[1] else {
            panic!("user reminder")
        };
        assert!(content.as_str().unwrap().contains("<\\/system-reminder>"));
    }

    #[test]
    fn deferred_tools_are_not_declared() {
        let mut opts = options(vec![user_input("hi")]);
        opts.tools = Some(vec![ToolSchema {
            defer_loading: Some(true),
            name: "later".into(),
            description: "d".into(),
            parameters: Default::default(),
        }]);
        let context = to_pi_context(&opts, false, |_| {}, None).unwrap();
        assert!(context.tools.is_none());
    }

    #[test]
    fn image_dimensions_round_inward_and_preserve_aspect() {
        assert_eq!(
            request_image_dimensions(2048, 2048, 2048 * 2048, None, None),
            (2048, 2048)
        );
        let (w, h) = request_image_dimensions(4000, 1000, 1_000_000, None, None);
        assert!((w as u64) * (h as u64) <= 1_000_000);
        assert!(w >= h);
    }
}
