//! Map system snapshots, tool changes, and conversation turns to Messages.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use dsh_llm_llm::units::u085a::{
    ContentBlock, GenerateOptions, ImageAttachmentRef, LlmError, Message, RequestMessage,
    extract_text_content, request_image_handle_text,
};

use super::replay::read_replay;
use super::types::{
    DeepSeekConnectionOptions, DeepSeekFileId, ImageAttachmentAccessResolver, RequestImageVersion,
};
use super::wire_types::{
    WireBlock, WireImageSource, WireInput, WireMessage, WireOutputConfig, WireRequest, WireRole,
    WireThinking, WireTool, WireToolReference,
};

fn unsupported(kind: impl AsRef<str>) -> LlmError {
    LlmError::new(
        format!("DeepSeek Messages cannot represent {}", kind.as_ref()),
        "UNSUPPORTED_CONTENT",
    )
}

/// Historical arguments that Messages cannot represent use empty input.
pub fn tool_input(raw: &str) -> Map<String, Value> {
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

fn assistant_blocks(
    message: &Message,
    model: &str,
    on_replay_degrade: Option<&dyn Fn(&str)>,
) -> Result<Vec<WireBlock>, LlmError> {
    let replay = read_replay(message, model, on_replay_degrade);
    let mut out = Vec::new();
    for (index, block) in message.content().iter().enumerate() {
        match block {
            ContentBlock::Text { text } if !text.is_empty() => {
                out.push(WireBlock::Text { text: text.clone() });
            }
            ContentBlock::Text { .. } => {}
            ContentBlock::Reasoning { text } => out.push(WireBlock::Thinking {
                thinking: text.clone(),
                signature: replay
                    .as_ref()
                    .and_then(|blocks| blocks.get(index))
                    .and_then(|block| block.signature.clone()),
            }),
            ContentBlock::ToolCall {
                id,
                name,
                arguments,
            } => out.push(WireBlock::ToolUse {
                id: id.clone(),
                name: name.clone(),
                input: tool_input(arguments),
            }),
            other => {
                return Err(unsupported(format!(
                    "assistant content {}",
                    other.block_type()
                )));
            }
        }
    }
    Ok(out)
}

fn assistant_blocks_without_replay(content: &[ContentBlock]) -> Result<Vec<WireBlock>, LlmError> {
    let mut out = Vec::new();
    for block in content {
        match block {
            ContentBlock::Text { text } if !text.is_empty() => {
                out.push(WireBlock::Text { text: text.clone() });
            }
            ContentBlock::Text { .. } => {}
            ContentBlock::Reasoning { text } => out.push(WireBlock::Thinking {
                thinking: text.clone(),
                signature: None,
            }),
            ContentBlock::ToolCall {
                id,
                name,
                arguments,
            } => out.push(WireBlock::ToolUse {
                id: id.clone(),
                name: name.clone(),
                input: tool_input(arguments),
            }),
            other => {
                return Err(unsupported(format!(
                    "assistant content {}",
                    other.block_type()
                )));
            }
        }
    }
    Ok(out)
}

struct InputContext<'a> {
    images: &'a HashMap<String, RequestImageVersion>,
    access: Option<&'a ImageAttachmentAccessResolver>,
    file_ids: Option<&'a HashMap<String, DeepSeekFileId>>,
}

fn input_blocks(
    blocks: &[ContentBlock],
    context: &InputContext<'_>,
) -> Result<Vec<WireInput>, LlmError> {
    let mut out = Vec::new();
    for block in blocks {
        match block {
            ContentBlock::Text { text } if !text.is_empty() => {
                out.push(WireInput::Text { text: text.clone() });
            }
            ContentBlock::Text { .. }
            | ContentBlock::Reasoning { .. }
            | ContentBlock::ToolCall { .. } => {}
            ContentBlock::Image { attachment, .. } => {
                let Some(version) = context.images.get(attachment.attachment_id.as_str()) else {
                    return Err(LlmError::new(
                        "DeepSeek Messages request image is missing",
                        "INVALID_REQUEST",
                    ));
                };
                let file_id = context
                    .file_ids
                    .map(|ids| ids.get(attachment.attachment_id.as_str()));
                if context.file_ids.is_some() && file_id.is_none() {
                    return Err(LlmError::new(
                        "DeepSeek Messages request file id is missing",
                        "INVALID_REQUEST",
                    ));
                }
                let access = context.access.and_then(|resolve| resolve(attachment));
                out.push(WireInput::Text {
                    text: request_image_handle_text(
                        attachment,
                        version.width as u32,
                        version.height as u32,
                        access.as_ref().map(|access| access.readonly_path.as_str()),
                    ),
                });
                out.push(WireInput::Image {
                    source: match file_id.flatten() {
                        Some(file_id) => WireImageSource::File {
                            file_id: file_id.clone(),
                        },
                        None => WireImageSource::Base64 {
                            media_type: version.media_type.clone(),
                            data: version.data_base64.clone(),
                        },
                    },
                });
            }
            other => {
                return Err(unsupported(format!(
                    "user/tool-result content {}",
                    other.block_type()
                )));
            }
        }
    }
    Ok(out)
}

fn flush_system_updates(
    messages: &mut Vec<WireMessage>,
    system_updates: &mut Vec<WireMessage>,
) -> Result<(), LlmError> {
    if system_updates.is_empty() {
        return Ok(());
    }
    if messages
        .last()
        .is_none_or(|message| message.role != WireRole::User)
    {
        return Err(unsupported(
            "system update without a preceding user or tool-result turn",
        ));
    }
    messages.append(system_updates);
    Ok(())
}

fn wire_message(role: WireRole, content: Vec<WireBlock>) -> WireMessage {
    WireMessage { role, content }
}

/// Serialize one complete request using already prepared image bytes.
pub fn serialize(
    options: &GenerateOptions,
    connection: &DeepSeekConnectionOptions,
    history: &[RequestMessage],
    images: &HashMap<String, RequestImageVersion>,
    access: Option<&ImageAttachmentAccessResolver>,
    on_replay_degrade: Option<&dyn Fn(&str)>,
    file_ids: Option<&HashMap<String, DeepSeekFileId>>,
) -> Result<WireRequest, LlmError> {
    let model = connection
        .models
        .iter()
        .find(|entry| entry.id == options.model);
    let in_history =
        model.and_then(|entry| entry.system_prompt_update.as_deref()) == Some("in-history");
    let input = InputContext {
        images,
        access,
        file_ids,
    };
    let mut messages: Vec<WireMessage> = Vec::new();
    let mut history_system: Option<String> = None;
    let mut system_updates: Vec<WireMessage> = Vec::new();

    for message in history {
        if message.role() == "developer" {
            let mut content = Vec::new();
            for block in message.content() {
                match block {
                    ContentBlock::Text { text } if !text.is_empty() => {
                        content.push(WireBlock::Text { text: text.clone() });
                    }
                    ContentBlock::Text { .. } => {}
                    ContentBlock::ToolAddition { tool_name } => {
                        content.push(WireBlock::ToolAddition {
                            tool: WireToolReference::new(tool_name),
                        });
                    }
                    ContentBlock::ToolRemoval { tool_name } => {
                        content.push(WireBlock::ToolRemoval {
                            tool: WireToolReference::new(tool_name),
                        });
                    }
                    other => {
                        return Err(unsupported(format!(
                            "developer content {}",
                            other.block_type()
                        )));
                    }
                }
            }
            if !content.is_empty() {
                system_updates.push(wire_message(WireRole::System, content));
            }
            continue;
        }
        if message.content().iter().any(|block| {
            matches!(
                block,
                ContentBlock::ToolAddition { .. } | ContentBlock::ToolRemoval { .. }
            )
        }) {
            return Err(unsupported("tool-change blocks outside developer messages"));
        }
        if message.role() == "system" {
            if message
                .content()
                .iter()
                .any(|block| !matches!(block, ContentBlock::Text { .. }))
            {
                return Err(unsupported("non-text system message"));
            }
            let text = extract_text_content(message.content(), "\n\n", true);
            if text.is_empty() {
                continue;
            }
            if in_history && !messages.is_empty() {
                system_updates.push(wire_message(
                    WireRole::System,
                    vec![WireBlock::Text { text }],
                ));
            } else {
                history_system = match history_system {
                    Some(existing) => Some(format!("{existing}\n\n{text}")),
                    None => Some(text),
                };
            }
            continue;
        }

        let content: Vec<WireBlock> = match message.role() {
            "assistant" => match message.message() {
                Some(message) => assistant_blocks(message, &options.model, on_replay_degrade)?,
                None => assistant_blocks_without_replay(message.content())?,
            },
            "tool" => {
                let Message::Tool {
                    tool_call_id,
                    is_error,
                    ..
                } = message.message().ok_or_else(|| {
                    LlmError::new(
                        "DeepSeek Messages tool result has no matching call",
                        "INVALID_REQUEST",
                    )
                })?
                else {
                    return Err(LlmError::new(
                        "DeepSeek Messages tool result has no matching call",
                        "INVALID_REQUEST",
                    ));
                };
                vec![WireBlock::ToolResult {
                    tool_use_id: tool_call_id.clone(),
                    content: input_blocks(message.content(), &input)?,
                    is_error: *is_error,
                }]
            }
            _ => {
                let mut content = Vec::new();
                for block in message.content() {
                    content.extend(
                        input_blocks(std::slice::from_ref(block), &input)?
                            .into_iter()
                            .map(WireBlock::from),
                    );
                }
                content
            }
        };
        if matches!(message.role(), "user" | "assistant") && content.is_empty() {
            continue;
        }
        if message.role() == "assistant" {
            flush_system_updates(&mut messages, &mut system_updates)?;
        }
        let wire_role = if message.role() == "tool" {
            WireRole::User
        } else {
            match message.role() {
                "assistant" => WireRole::Assistant,
                "system" => WireRole::System,
                _ => WireRole::User,
            }
        };
        if let Some(previous) = messages
            .last_mut()
            .filter(|previous| previous.role == wire_role)
        {
            previous.content.extend(content);
        } else {
            messages.push(wire_message(wire_role, content));
        }
    }
    flush_system_updates(&mut messages, &mut system_updates)?;

    let mut pending = HashSet::<String>::new();
    for message in &mut messages {
        if message.role == WireRole::Assistant {
            let calls: Vec<String> = message
                .content
                .iter()
                .filter_map(|block| match block {
                    WireBlock::ToolUse { id, .. } => Some(id.clone()),
                    _ => None,
                })
                .collect();
            pending = calls.iter().cloned().collect();
            if pending.len() != calls.len() {
                return Err(LlmError::new(
                    "DeepSeek Messages duplicate tool call id",
                    "INVALID_REQUEST",
                ));
            }
        } else if message.role == WireRole::User {
            let mut results = Vec::new();
            let mut ordinary = Vec::new();
            for block in std::mem::take(&mut message.content) {
                if let WireBlock::ToolResult { tool_use_id, .. } = &block {
                    if !pending.remove(tool_use_id) {
                        return Err(LlmError::new(
                            "DeepSeek Messages tool result has no matching call",
                            "INVALID_REQUEST",
                        ));
                    }
                    results.push(block);
                } else {
                    ordinary.push(block);
                }
            }
            if !pending.is_empty() {
                return Err(LlmError::new(
                    "DeepSeek Messages tool calls need immediate results",
                    "INVALID_REQUEST",
                ));
            }
            results.extend(ordinary);
            message.content = results;
        }
    }
    if !pending.is_empty() {
        return Err(LlmError::new(
            "DeepSeek Messages history ends with unresolved tools",
            "INVALID_REQUEST",
        ));
    }

    let effort = options
        .reasoning_effort
        .clone()
        .or_else(|| connection.defaults.reasoning_effort.clone())
        .unwrap_or_else(|| {
            if connection.defaults.thinking.as_deref() == Some("disabled") {
                "off".into()
            } else {
                "high".into()
            }
        });
    if !matches!(effort.as_str(), "off" | "low" | "high" | "max")
        || (connection.defaults.thinking.as_deref() == Some("disabled") && effort != "off")
    {
        return Err(LlmError::new(
            format!("DeepSeek Messages does not support reasoning effort {effort}"),
            "UNSUPPORTED_REASONING_EFFORT",
        ));
    }
    let system = [options.system.clone(), history_system]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    Ok(WireRequest {
        model: options.model.clone(),
        stream: true,
        max_tokens: options
            .max_tokens
            .or_else(|| model.and_then(|entry| entry.max_tokens))
            .unwrap_or(connection.max_tokens),
        messages,
        system: (!system.is_empty()).then_some(system),
        thinking: WireThinking {
            kind: if effort == "off" {
                "disabled"
            } else {
                "enabled"
            }
            .into(),
        },
        output_config: (effort != "off").then_some(WireOutputConfig { effort }),
        temperature: options.temperature,
        stop_sequences: options.stop.clone(),
        tools: options.tools.as_ref().map(|tools| {
            tools
                .iter()
                .map(|tool| WireTool {
                    name: tool.name.clone(),
                    description: tool.description.clone(),
                    input_schema: tool.parameters.clone(),
                    defer_loading: (tool.defer_loading == Some(true)).then_some(true),
                })
                .collect()
        }),
    })
}

/// Convenience JSON serialization of [`serialize`].
pub fn serialize_value(
    options: &GenerateOptions,
    connection: &DeepSeekConnectionOptions,
    history: &[RequestMessage],
    images: &HashMap<String, RequestImageVersion>,
    access: Option<&ImageAttachmentAccessResolver>,
    on_replay_degrade: Option<&dyn Fn(&str)>,
    file_ids: Option<&HashMap<String, DeepSeekFileId>>,
) -> Result<Value, LlmError> {
    serde_json::to_value(serialize(
        options,
        connection,
        history,
        images,
        access,
        on_replay_degrade,
        file_ids,
    )?)
    .map_err(|error| {
        LlmError::new(
            format!("DeepSeek Messages request is not serializable: {error}"),
            "INVALID_REQUEST",
        )
    })
}

#[allow(dead_code)]
fn attachment_id(reference: &ImageAttachmentRef) -> &str {
    reference.attachment_id.as_str()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u087b::types::{DeepSeekFilePolicy, RequestDefaults};
    use dsh_llm_llm::units::u085a::{
        Message, MessageSource, RequestUserInput, ResolvedRetryPolicy, RetryMode,
        create_assistant_message, create_tool_result_message,
    };

    fn connection() -> DeepSeekConnectionOptions {
        DeepSeekConnectionOptions {
            base_url: "https://api.deepseek.com".into(),
            defaults: RequestDefaults::default(),
            max_tokens: 1000,
            default_context_window: 100_000,
            models: crate::units::u087b::models::default_models(),
            stream_idle_timeout_ms: 1,
            max_request_files_bytes: 1,
            max_inline_request_image_bytes: 1,
            max_images_per_request: 1,
            image_offload_byte_quantum: 1,
            inline_image_offload_byte_quantum: 1,
            image_offload_count_quantum: 1,
            files_api_timeout_ms: 1,
            file_policy: DeepSeekFilePolicy {
                expires_after_seconds: 1,
                refresh_margin_seconds: 1,
                quota_cleanup_batch: 1,
                upload_concurrency: 1,
                upload_timeout_ms: 1,
                upload_max_retries: 1,
                upload_retry_delay_ms: 1,
            },
            retry_policy: ResolvedRetryPolicy {
                max_retries: 1,
                initial_delay_ms: 1,
                max_delay_ms: 1,
                jitter_ratio: 0.0,
                retryable_codes: vec![],
                mode: RetryMode::Normal,
            },
        }
    }

    fn options(messages: Vec<RequestMessage>) -> GenerateOptions {
        GenerateOptions {
            provider: "deepseek".into(),
            model: "deepseek-flash".into(),
            reasoning_effort: None,
            messages,
            system: Some("outer".into()),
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

    fn durable(role: &str, content: Vec<ContentBlock>) -> RequestMessage {
        match role {
            "system" => RequestMessage::Message(Message::System {
                id: "s".into(),
                content,
                source: MessageSource::SystemPrompt {
                    complete: None,
                    reset: None,
                    sections: None,
                },
            }),
            "developer" => RequestMessage::Message(Message::Developer {
                id: "d".into(),
                content,
                source: MessageSource::User,
            }),
            _ => RequestMessage::UserInput(RequestUserInput {
                role: role.into(),
                content,
            }),
        }
    }

    #[test]
    fn serializes_system_updates_merges_turns_and_reorders_results() {
        let history = vec![
            durable(
                "system",
                vec![ContentBlock::Text {
                    text: "snapshot".into(),
                }],
            ),
            durable(
                "user",
                vec![ContentBlock::Text {
                    text: "first".into(),
                }],
            ),
            durable(
                "developer",
                vec![ContentBlock::Text {
                    text: "update".into(),
                }],
            ),
            RequestMessage::Message(create_assistant_message(
                vec![
                    ContentBlock::Text {
                        text: "calling".into(),
                    },
                    ContentBlock::ToolCall {
                        id: "c1".into(),
                        name: "tool".into(),
                        arguments: "{\"x\":1}".into(),
                    },
                ],
                "deepseek",
                "deepseek-flash",
                None,
            )),
            RequestMessage::Message(create_tool_result_message(
                "c1".into(),
                vec![ContentBlock::Text { text: "out".into() }],
                false,
            )),
            durable(
                "user",
                vec![ContentBlock::Text {
                    text: "next".into(),
                }],
            ),
        ];
        let request = serialize(
            &options(history.clone()),
            &connection(),
            &history,
            &HashMap::new(),
            None,
            None,
            None,
        )
        .unwrap();
        let json = serde_json::to_value(&request).unwrap();
        assert_eq!(json["system"], serde_json::json!("outer\n\nsnapshot"));
        assert_eq!(json["messages"][1]["role"], serde_json::json!("system"));
        assert_eq!(
            json["messages"][1]["content"][0]["text"],
            serde_json::json!("update")
        );
        assert_eq!(json["messages"][3]["role"], serde_json::json!("user"));
        assert_eq!(
            json["messages"][3]["content"][0]["type"],
            serde_json::json!("tool_result")
        );
        assert_eq!(
            json["messages"][3]["content"][1]["text"],
            serde_json::json!("next")
        );
        assert_eq!(json["thinking"], serde_json::json!({"type":"enabled"}));
        assert_eq!(json["output_config"], serde_json::json!({"effort":"high"}));
    }

    #[test]
    fn serializes_images_as_file_references_or_inline_bytes() {
        let attachment = dsh_llm_llm::units::u085a::ImageAttachmentRef {
            attachment_id: dsh_llm_llm::units::u085a::AttachmentId::new("sha256:image").unwrap(),
            width: 10,
            height: 20,
            bytes: 30,
            media_type: dsh_llm_llm::units::u085a::ImageMediaType::Png,
            name: None,
            original_dimensions: None,
        };
        let history = vec![durable(
            "user",
            vec![ContentBlock::Image {
                attachment: attachment.clone(),
                offloaded: None,
            }],
        )];
        let version = RequestImageVersion {
            variant_id: crate::units::u087b::types::ImageVariantId::new("sha256:variant").unwrap(),
            attachment: attachment.clone(),
            data_base64: "aGk=".into(),
            media_type: "image/png".into(),
            bytes: 2,
            width: 10,
            height: 20,
            has_alpha: false,
        };
        let images = HashMap::from([(attachment.attachment_id.to_string(), version)]);
        let inline = serialize(
            &options(history.clone()),
            &connection(),
            &history,
            &images,
            None,
            None,
            None,
        )
        .unwrap();
        let inline_json = serde_json::to_value(&inline).unwrap();
        assert_eq!(
            inline_json["messages"][0]["content"][1]["source"],
            serde_json::json!({"type":"base64","media_type":"image/png","data":"aGk="})
        );
        let files = HashMap::from([(
            attachment.attachment_id.to_string(),
            crate::units::u087b::types::DeepSeekFileId::new("file-1"),
        )]);
        let uploaded = serialize(
            &options(history.clone()),
            &connection(),
            &history,
            &images,
            None,
            None,
            Some(&files),
        )
        .unwrap();
        let uploaded_json = serde_json::to_value(&uploaded).unwrap();
        assert_eq!(
            uploaded_json["messages"][0]["content"][1]["source"],
            serde_json::json!({"type":"file","file_id":"file-1"})
        );
    }

    #[test]
    fn rejects_unresolved_or_missing_tool_results() {
        let assistant = RequestMessage::Message(create_assistant_message(
            vec![ContentBlock::ToolCall {
                id: "c1".into(),
                name: "tool".into(),
                arguments: "{}".into(),
            }],
            "deepseek",
            "deepseek-flash",
            None,
        ));
        let history = vec![assistant];
        let error = serialize(
            &options(history.clone()),
            &connection(),
            &history,
            &HashMap::new(),
            None,
            None,
            None,
        )
        .unwrap_err();
        assert_eq!(
            error.failure.message,
            "DeepSeek Messages history ends with unresolved tools"
        );
    }
}
