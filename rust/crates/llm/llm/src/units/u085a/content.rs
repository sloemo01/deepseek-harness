//! Content-block projection helpers shared by adapters and token accounting.

use std::collections::{HashMap, HashSet};

use super::message::RequestMessage;
use super::types::{
    ContentBlock, FileAttachmentRef, ImageAttachmentRef, LlmFailure, LlmImageRequestBudget,
    RequestImageAttachment, ToolHistory, ToolSchema, ToolUpdate,
};

fn quoted(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_owned())
}

fn digest8(id: &str) -> &str {
    const PREFIX: &str = "sha256:";
    let start = if id.starts_with(PREFIX) {
        PREFIX.len()
    } else {
        0
    };
    let end = (start + 8).min(id.len());
    &id[start..end]
}

fn image_identity(reference: &ImageAttachmentRef) -> String {
    match &reference.name {
        None => reference.attachment_id.to_string(),
        Some(name) => format!("{} ({})", quoted(name), reference.attachment_id),
    }
}

fn extension(media_type: &str) -> &'static str {
    match media_type {
        "image/png" => ".png",
        "image/jpeg" => ".jpg",
        "image/webp" => ".webp",
        "image/gif" => ".gif",
        _ => ".img",
    }
}

fn normalized_access_text(reference: &ImageAttachmentRef, readonly_path: &str) -> String {
    format!(
        " Normalized copy (read-only; may be resized or re-encoded): {} ({}x{}px, {}). Source dimensions, format, and byte size may differ. Copy to a writable path ending in {} before editing.",
        quoted(readonly_path),
        reference.width,
        reference.height,
        reference.media_type,
        extension(reference.media_type.as_str())
    )
}

/// Stable text shown to a model that cannot accept one durable image reference.
pub fn text_only_image_text(reference: &ImageAttachmentRef) -> String {
    format!(
        "[image omitted because this model accepts text only; attachment sha256:{}]",
        digest8(reference.attachment_id.as_str())
    )
}

/// Stable model-facing handle for one exact request image.
pub fn request_image_handle_text(
    reference: &ImageAttachmentRef,
    width: u32,
    height: u32,
    readonly_path: Option<&str>,
) -> String {
    let preview = format!(
        "Image {}; request preview {}x{}px.",
        image_identity(reference),
        width,
        height
    );
    match readonly_path {
        None => format!(
            "{preview} It may be resized or re-encoded; source dimensions, format, and byte size may differ."
        ),
        Some(path) => preview + &normalized_access_text(reference, path),
    }
}

/// Stable per-image placeholder for a request-limit omission.
pub fn offloaded_image_text(reference: &ImageAttachmentRef, readonly_path: Option<&str>) -> String {
    let identity = format!(
        "image omitted to fit request image limits; {}.",
        image_identity(reference)
    );
    match readonly_path {
        None => format!(
            "[{identity} No local normalized image path is available; ask the user to attach it again if needed.]"
        ),
        Some(path) => format!("[{}{}]", identity, normalized_access_text(reference, path)),
    }
}

pub fn content_has_image(content: &[ContentBlock]) -> bool {
    content.iter().any(ContentBlock::is_image)
}
pub fn content_has_file(content: &[ContentBlock]) -> bool {
    content.iter().any(ContentBlock::is_file)
}

/// Stable model-facing handle for one durable file reference.
pub fn file_handle_text(reference: &FileAttachmentRef, readonly_path: Option<&str>) -> String {
    let identity = format!(
        "File {} ({} bytes, sha256:{})",
        quoted(&reference.name),
        reference.bytes,
        digest8(reference.attachment_id.as_str())
    );
    match readonly_path {
        None => format!(
            "[{identity} was uploaded, but the current execution environment cannot access a readable path. Report that limitation if its contents are needed; do not claim to have read it.]"
        ),
        Some(path) => format!(
            "[{identity}: verbatim read-only copy saved at {}. Read that path with your file tools when its contents are needed; copy it to a writable location before modifying it. When delegating file work, include this saved path in the delegation prompt; only subagents sharing this execution environment can read it.]",
            quoted(path)
        ),
    }
}

fn replace_files_with_handles(
    blocks: &[ContentBlock],
    resolve_path: &mut dyn FnMut(&FileAttachmentRef) -> Option<String>,
) -> Vec<ContentBlock> {
    blocks
        .iter()
        .map(|block| match block {
            ContentBlock::File { attachment } => ContentBlock::Text {
                text: file_handle_text(attachment, resolve_path(attachment).as_deref()),
            },
            other => other.clone(),
        })
        .collect()
}

/// Project file content into deterministic handle text for every model route.
pub fn project_files_to_text(
    messages: &[RequestMessage],
    mut resolve_path: impl FnMut(&FileAttachmentRef) -> Option<String>,
) -> Vec<RequestMessage> {
    if !messages
        .iter()
        .any(|message| content_has_file(message.content()))
    {
        return messages.to_vec();
    }
    messages
        .iter()
        .map(|message| {
            if !content_has_file(message.content()) {
                message.clone()
            } else {
                message.with_content(replace_files_with_handles(
                    message.content(),
                    &mut resolve_path,
                ))
            }
        })
        .collect()
}

/// Project offloaded occurrences into deterministic placeholder text.
pub fn project_offloaded_images(
    messages: &[RequestMessage],
    mut placeholder: impl FnMut(&ImageAttachmentRef) -> String,
) -> Vec<RequestMessage> {
    messages
        .iter()
        .map(|message| {
            if !message
                .content()
                .iter()
                .any(|block| matches!(block.as_image(), Some((_, true))))
            {
                return message.clone();
            }
            let content = message
                .content()
                .iter()
                .map(|block| match block.as_image() {
                    Some((reference, true)) => ContentBlock::Text {
                        text: placeholder(reference),
                    },
                    _ => block.clone(),
                })
                .collect();
            message.with_content(content)
        })
        .collect()
}

/// Project every image occurrence for a text-only model.
pub fn project_images_for_text_model(messages: &[RequestMessage]) -> Vec<RequestMessage> {
    if !messages
        .iter()
        .any(|message| content_has_image(message.content()))
    {
        return messages.to_vec();
    }
    messages
        .iter()
        .map(|message| {
            if !content_has_image(message.content()) {
                return message.clone();
            }
            let content = message
                .content()
                .iter()
                .map(|block| match block.as_image() {
                    Some((reference, _)) => ContentBlock::Text {
                        text: text_only_image_text(reference),
                    },
                    None => block.clone(),
                })
                .collect();
            message.with_content(content)
        })
        .collect()
}

/// Request messages and tools after one route's tool update projection.
pub struct ProjectedToolUpdates {
    pub messages: Vec<RequestMessage>,
    pub tools: Option<Vec<ToolSchema>>,
}

fn without_developer_messages(messages: &[RequestMessage]) -> Vec<RequestMessage> {
    messages
        .iter()
        .filter(|message| message.role() != "developer")
        .cloned()
        .collect()
}

fn strip_defer(mut tool: ToolSchema) -> ToolSchema {
    tool.defer_loading = None;
    tool
}

fn tool_declarations(history: &ToolHistory) -> Vec<ToolSchema> {
    let mut order = Vec::<String>::new();
    let mut declarations = HashMap::<String, ToolSchema>::new();
    for tool in &history.tools {
        order.push(tool.name.clone());
        declarations.insert(tool.name.clone(), tool.clone());
    }
    for update in &history.updates {
        for tool in &update.additions {
            if !declarations.contains_key(&tool.name) {
                let mut deferred = tool.clone();
                deferred.defer_loading = Some(true);
                order.push(tool.name.clone());
                declarations.insert(tool.name.clone(), deferred);
            }
        }
    }
    order
        .into_iter()
        .filter_map(|name| declarations.get(&name).cloned())
        .collect()
}

fn rebase_addition_only_history(
    history: &ToolHistory,
    messages: &HashMap<String, Vec<ContentBlock>>,
) -> ToolHistory {
    let mut available = HashMap::<String, ToolSchema>::new();
    for tool in &history.tools {
        available.insert(tool.name.clone(), tool.clone());
    }
    let mut baseline = history.tools.clone();
    let mut retained_from = 0usize;
    for (index, update) in history.updates.iter().enumerate() {
        let additions: HashMap<_, _> = update
            .additions
            .iter()
            .map(|tool| (tool.name.clone(), tool.clone()))
            .collect();
        let mut reset = available.is_empty() && !additions.is_empty();
        if let Some(content) = messages.get(&update.message_id) {
            for block in content {
                match block {
                    ContentBlock::ToolAddition { tool_name } => {
                        if let Some(tool) = additions.get(tool_name) {
                            available.insert(tool.name.clone(), strip_defer(tool.clone()));
                        }
                    }
                    ContentBlock::ToolRemoval { tool_name } => {
                        reset = true;
                        available.remove(tool_name);
                    }
                    _ => {}
                }
            }
        }
        if reset {
            baseline = available.values().cloned().collect();
            retained_from = index + 1;
        }
    }
    if retained_from == 0 {
        history.clone()
    } else {
        ToolHistory {
            tools: baseline,
            updates: history.updates[retained_from..].to_vec(),
        }
    }
}

/// Construct provider declarations from session-folded history and filter update messages.
pub fn project_tool_updates(
    messages: &[RequestMessage],
    tools: Option<&[ToolSchema]>,
    tool_update: Option<ToolUpdate>,
    history: Option<&ToolHistory>,
) -> ProjectedToolUpdates {
    if tool_update.is_none() {
        let immediate = tools.map(|tools| {
            tools
                .iter()
                .map(|tool| strip_defer(tool.clone()))
                .collect::<Vec<_>>()
        });
        return ProjectedToolUpdates {
            messages: without_developer_messages(messages),
            tools: immediate.map_or_else(|| tools.map(<[_]>::to_vec), Some),
        };
    }
    let Some(history) = history else {
        return ProjectedToolUpdates {
            messages: without_developer_messages(messages),
            tools: tools.map(<[_]>::to_vec),
        };
    };
    let updates: HashMap<String, Vec<ContentBlock>> = messages
        .iter()
        .filter(|message| message.role() == "developer")
        .filter_map(|message| {
            message
                .id()
                .map(|id| (id.to_owned(), message.content().to_vec()))
        })
        .collect();
    if history
        .updates
        .iter()
        .any(|update| !updates.contains_key(&update.message_id))
    {
        return ProjectedToolUpdates {
            messages: without_developer_messages(messages),
            tools: tools.map(<[_]>::to_vec),
        };
    }

    let projected_history = if tool_update == Some(ToolUpdate::AdditionOnly) {
        rebase_addition_only_history(history, &updates)
    } else {
        history.clone()
    };
    let declarations = tool_declarations(&projected_history);
    let declaration_names: HashSet<_> = declarations.iter().map(|tool| tool.name.clone()).collect();
    let update_ids: HashSet<_> = history
        .updates
        .iter()
        .map(|update| update.message_id.clone())
        .collect();
    let retained_update_ids: HashSet<_> = projected_history
        .updates
        .iter()
        .map(|update| update.message_id.clone())
        .collect();
    let mut offered: HashSet<_> = projected_history
        .tools
        .iter()
        .filter(|tool| tool.defer_loading != Some(true))
        .map(|tool| tool.name.clone())
        .collect();
    let mut projected = Vec::new();
    for message in messages {
        if message.role() != "developer" {
            projected.push(message.clone());
            continue;
        }
        let Some(id) = message.id() else { continue };
        if !update_ids.contains(id) {
            continue;
        }
        let mut content = Vec::new();
        for block in message.content() {
            match block {
                ContentBlock::ToolAddition { tool_name } => {
                    if retained_update_ids.contains(id)
                        && declaration_names.contains(tool_name)
                        && !offered.contains(tool_name)
                    {
                        offered.insert(tool_name.clone());
                        content.push(block.clone());
                    }
                }
                ContentBlock::ToolRemoval { tool_name } => {
                    if tool_update == Some(ToolUpdate::InHistory) && offered.remove(tool_name) {
                        content.push(block.clone());
                    }
                }
                _ => content.push(block.clone()),
            }
        }
        if !content.is_empty() {
            projected.push(message.with_content(content))
        }
    }
    ProjectedToolUpdates {
        messages: projected,
        tools: Some(declarations),
    }
}

fn base64_length(bytes: u64) -> u64 {
    bytes.div_ceil(3) * 4
}

fn retained_image_blocks(messages: &[RequestMessage]) -> Vec<(ImageAttachmentRef, bool)> {
    let mut images = Vec::new();
    for message in messages {
        for block in message.content() {
            if let ContentBlock::Image {
                attachment,
                offloaded,
            } = block
            {
                if *offloaded != Some(true) {
                    images.push((attachment.clone(), false))
                }
            }
        }
    }
    images
}

/// Collect one reference per retained attachment for request encoding, in message order.
pub fn unique_request_image_refs(messages: &[RequestMessage]) -> Vec<ImageAttachmentRef> {
    let mut seen = HashSet::new();
    let mut refs = Vec::new();
    for (reference, _) in retained_image_blocks(messages) {
        if seen.insert(reference.attachment_id.clone()) {
            refs.push(reference)
        }
    }
    refs
}

fn offloaded_image_prefix_count(lengths: &[u64], budget: &LlmImageRequestBudget) -> usize {
    let total: u64 = lengths.iter().sum();
    let excess_count = budget
        .max_images
        .map_or(0, |max| lengths.len().saturating_sub(max as usize) as u64);
    let excess_bytes = budget.max_bytes.map_or(0, |max| total.saturating_sub(max));
    if excess_count == 0 && excess_bytes == 0 {
        return 0;
    }
    let count_quantum = budget.count_quantum.unwrap_or(1).max(1);
    let byte_quantum = budget.byte_quantum.unwrap_or(1).max(1);
    let remove_count = if excess_count == 0 {
        0
    } else {
        excess_count.div_ceil(count_quantum) * count_quantum
    } as usize;
    let remove_bytes = if excess_bytes == 0 {
        0
    } else {
        excess_bytes.div_ceil(byte_quantum) * byte_quantum
    };
    let mut count = 0usize;
    let mut removed_bytes = 0u64;
    for image_bytes in lengths {
        let byte_target_met = remove_bytes == 0
            || if byte_quantum == 1 {
                removed_bytes >= remove_bytes
            } else {
                removed_bytes > remove_bytes
            };
        if count >= remove_count && byte_target_met {
            break;
        }
        removed_bytes += image_bytes;
        count += 1;
    }
    count
}

/// Number of oldest retained occurrences a route must still offload before the request fits.
pub fn required_image_offload(
    messages: &[RequestMessage],
    budget: &LlmImageRequestBudget,
    mut version_bytes: impl FnMut(&ImageAttachmentRef) -> u64,
) -> usize {
    let lengths: Vec<u64> = retained_image_blocks(messages)
        .into_iter()
        .map(|(reference, _)| {
            let bytes = version_bytes(&reference);
            if matches!(
                budget.representation,
                super::types::ImageBudgetRepresentation::Base64
            ) {
                base64_length(bytes)
            } else {
                bytes
            }
        })
        .collect();
    offloaded_image_prefix_count(&lengths, budget)
}

/// Build the structured offload failure when retained request versions exceed a route budget.
pub fn request_image_budget_failure(
    messages: &[RequestMessage],
    versions: &HashMap<String, RequestImageAttachment>,
    budget: &LlmImageRequestBudget,
    overflow_message: &str,
) -> Option<LlmFailure> {
    let offload_images = required_image_offload(messages, budget, |reference| {
        versions
            .get(reference.attachment_id.as_str())
            .map_or(0, |version| version.bytes)
    });
    if offload_images == 0 {
        return None;
    }
    let mut failure = LlmFailure::new(
        format!(
            "{overflow_message}; {offload_images} more oldest occurrence(s) must be offloaded."
        ),
        "IMAGE_OFFLOAD_REQUIRED",
    );
    failure.offload_images = Some(offload_images as u64);
    Some(failure)
}
