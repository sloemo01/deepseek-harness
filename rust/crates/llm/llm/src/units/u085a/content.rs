//! Content-block structure helpers and exact model-facing projection text.

use std::collections::{HashMap, HashSet};

use dsh_attachment_attachment::units::u009a::{
    AttachmentStore, FileAttachmentRef, ImageAttachmentRef, ImageMediaType, RequestImageAttachment,
};

use super::message::{MessageRole, RequestMessage};
use super::types::{ContentBlock, MessageId, ToolHistory, ToolSchema, ToolUpdate};

/// Execution-world path that model tools can use to read one normalized attachment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageAttachmentAccess {
    pub readonly_path: String,
}

/// Bridge attachment host storage into the mounted tool execution world.
pub fn resolve_image_attachment_access(
    attachments: &dyn AttachmentStore,
    map_host_path: impl Fn(&str) -> Option<String>,
    reference: &ImageAttachmentRef,
) -> Option<ImageAttachmentAccess> {
    let host_path = attachments.image_host_path(reference)?;
    map_host_path(&host_path).map(|readonly_path| ImageAttachmentAccess { readonly_path })
}

fn quoted(value: &str) -> String {
    dsh_prelude::serde_json::to_string(value).expect("strings serialize as JSON")
}

fn digest8(id: &str) -> String {
    id.chars().skip("sha256:".len()).take(8).collect()
}

fn image_identity(reference: &ImageAttachmentRef) -> String {
    match &reference.name {
        None => reference.attachment_id.to_string(),
        Some(name) => format!("{} ({})", quoted(name), reference.attachment_id),
    }
}

fn extension(media_type: ImageMediaType) -> &'static str {
    match media_type {
        ImageMediaType::Png => ".png",
        ImageMediaType::Jpeg => ".jpg",
        ImageMediaType::WebP => ".webp",
        ImageMediaType::Gif => ".gif",
    }
}

fn normalized_access_text(reference: &ImageAttachmentRef, access: &ImageAttachmentAccess) -> String {
    format!(
        " Normalized copy (read-only; may be resized or re-encoded): {} ({}x{}px, {}). Source dimensions, format, and byte size may differ. Copy to a writable path ending in {} before editing.",
        quoted(&access.readonly_path),
        reference.width,
        reference.height,
        reference.media_type,
        extension(reference.media_type),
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
    version: &RequestImageAttachment,
    access: Option<&ImageAttachmentAccess>,
) -> String {
    let preview = format!(
        "Image {}; request preview {}x{}px.",
        image_identity(reference), version.width, version.height
    );
    match access {
        None => format!("{preview} It may be resized or re-encoded; source dimensions, format, and byte size may differ."),
        Some(access) => preview + &normalized_access_text(reference, access),
    }
}

/// Stable per-image placeholder for a request-limit omission.
pub fn offloaded_image_text(reference: &ImageAttachmentRef, access: Option<&ImageAttachmentAccess>) -> String {
    let identity = format!("image omitted to fit request image limits; {}.", image_identity(reference));
    match access {
        None => format!("[{identity} No local normalized image path is available; ask the user to attach it again if needed.]"),
        Some(access) => format!("[{identity}{}]", normalized_access_text(reference, access)),
    }
}

pub fn content_has_image(content: &[ContentBlock]) -> bool {
    content.iter().any(|block| matches!(block, ContentBlock::Image { .. }))
}

pub fn content_has_file(content: &[ContentBlock]) -> bool {
    content.iter().any(|block| matches!(block, ContentBlock::File { .. }))
}

/// Stable model-facing handle for one durable file reference.
pub fn file_handle_text(reference: &FileAttachmentRef, readonly_path: Option<&str>) -> String {
    let identity = format!(
        "File {} ({} bytes, sha256:{})",
        quoted(&reference.name),
        reference.bytes,
        digest8(reference.attachment_id.as_str()),
    );
    match readonly_path {
        None => format!("[{identity} was uploaded, but the current execution environment cannot access a readable path. Report that limitation if its contents are needed; do not claim to have read it.]"),
        Some(path) => format!("[{identity}: verbatim read-only copy saved at {}. Read that path with your file tools when its contents are needed; copy it to a writable location before modifying it. When delegating file work, include this saved path in the delegation prompt; only subagents sharing this execution environment can read it.]", quoted(path)),
    }
}

fn replace_files_with_handles(
    blocks: &[ContentBlock],
    resolve_path: &mut impl FnMut(&FileAttachmentRef) -> Option<String>,
) -> Option<Vec<ContentBlock>> {
    let mut next: Option<Vec<ContentBlock>> = None;
    for (index, block) in blocks.iter().enumerate() {
        if let ContentBlock::File { attachment } = block {
            if next.is_none() {
                next = Some(blocks[..index].to_vec());
            }
            next.as_mut().expect("initialized").push(ContentBlock::Text {
                text: file_handle_text(attachment, resolve_path(attachment).as_deref()),
            });
            continue;
        }
        if let Some(next) = &mut next {
            next.push(block.clone());
        }
    }
    next
}

/// Project every file occurrence to deterministic handle text.
pub fn project_files_to_text(
    messages: &[RequestMessage],
    mut resolve_path: impl FnMut(&FileAttachmentRef) -> Option<String>,
) -> Vec<RequestMessage> {
    if !messages.iter().any(|message| content_has_file(message.content())) {
        return messages.to_vec();
    }
    messages
        .iter()
        .map(|message| match replace_files_with_handles(message.content(), &mut resolve_path) {
            None => message.clone(),
            Some(content) => message.with_content(content),
        })
        .collect()
}

fn replace_offloaded_images(
    blocks: &[ContentBlock],
    placeholder: &mut impl FnMut(&ImageAttachmentRef) -> String,
) -> Option<Vec<ContentBlock>> {
    let mut next: Option<Vec<ContentBlock>> = None;
    for (index, block) in blocks.iter().enumerate() {
        if let ContentBlock::Image { attachment, offloaded: true } = block {
            if next.is_none() {
                next = Some(blocks[..index].to_vec());
            }
            next.as_mut().expect("initialized").push(ContentBlock::Text { text: placeholder(attachment) });
            continue;
        }
        if let Some(next) = &mut next {
            next.push(block.clone());
        }
    }
    next
}

/// Project durable offloaded image occurrences into deterministic route-owned text.
pub fn project_offloaded_images(
    messages: &[RequestMessage],
    mut placeholder: impl FnMut(&ImageAttachmentRef) -> String,
) -> Vec<RequestMessage> {
    messages
        .iter()
        .map(|message| match replace_offloaded_images(message.content(), &mut placeholder) {
            None => message.clone(),
            Some(content) => message.with_content(content),
        })
        .collect()
}

fn replace_images_for_text_model(blocks: &[ContentBlock]) -> Option<Vec<ContentBlock>> {
    let mut next: Option<Vec<ContentBlock>> = None;
    for (index, block) in blocks.iter().enumerate() {
        if let ContentBlock::Image { attachment, .. } = block {
            if next.is_none() {
                next = Some(blocks[..index].to_vec());
            }
            next.as_mut().expect("initialized").push(ContentBlock::Text { text: text_only_image_text(attachment) });
            continue;
        }
        if let Some(next) = &mut next {
            next.push(block.clone());
        }
    }
    next
}

/// Project images into deterministic text for an exact text-only model.
pub fn project_images_for_text_model(messages: &[RequestMessage]) -> Vec<RequestMessage> {
    if !messages.iter().any(|message| content_has_image(message.content())) {
        return messages.to_vec();
    }
    messages
        .iter()
        .map(|message| match replace_images_for_text_model(message.content()) {
            None => message.clone(),
            Some(content) => message.with_content(content),
        })
        .collect()
}

/// Request messages and declarations after one route's tool-update projection.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedToolUpdates {
    pub messages: Vec<RequestMessage>,
    pub tools: Option<Vec<ToolSchema>>,
}

fn without_developer_messages(messages: &[RequestMessage]) -> Vec<RequestMessage> {
    messages.iter().filter(|message| message.role() != MessageRole::Developer).cloned().collect()
}

fn tool_declarations(history: &ToolHistory) -> HashMap<String, ToolSchema> {
    // Insertion order is not semantically significant for provider calls, but
    // deterministic ordering is part of replay/test stability. We keep a side
    // ordering in `ordered_declarations` rather than relying on HashMap order.
    let mut declarations = HashMap::new();
    for tool in &history.tools {
        declarations.insert(tool.name.clone(), tool.clone());
    }
    for update in &history.updates {
        for tool in &update.additions {
            declarations.entry(tool.name.clone()).or_insert_with(|| tool.clone().deferred());
        }
    }
    declarations
}

fn declaration_order(history: &ToolHistory) -> Vec<String> {
    let mut order = Vec::new();
    let mut seen = HashSet::new();
    for tool in &history.tools {
        if seen.insert(tool.name.clone()) { order.push(tool.name.clone()); }
    }
    for update in &history.updates {
        for tool in &update.additions {
            if seen.insert(tool.name.clone()) { order.push(tool.name.clone()); }
        }
    }
    order
}

fn rebase_addition_only_history(
    history: &ToolHistory,
    messages: &HashMap<MessageId, Vec<ContentBlock>>,
) -> ToolHistory {
    let mut available: HashMap<String, ToolSchema> = history.tools.iter().map(|tool| (tool.name.clone(), tool.clone())).collect();
    let mut baseline = history.tools.clone();
    let mut retained_from = 0usize;
    for (index, update) in history.updates.iter().enumerate() {
        let additions: HashMap<String, ToolSchema> = update.additions.iter().map(|tool| (tool.name.clone(), tool.clone())).collect();
        let mut reset = available.is_empty() && !additions.is_empty();
        if let Some(blocks) = messages.get(&update.message_id) {
            for block in blocks {
                match block {
                    ContentBlock::ToolAddition { tool_name } => {
                        if let Some(tool) = additions.get(tool_name) {
                            available.insert(tool.name.clone(), tool.clone().immediate());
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
            baseline.sort_by(|left, right| left.name.cmp(&right.name));
            retained_from = index + 1;
        }
    }
    if retained_from == 0 {
        history.clone()
    } else {
        ToolHistory { tools: baseline, updates: history.updates[retained_from..].to_vec() }
    }
}

/// Construct provider declarations from session-folded history without changing logged active tools.
pub fn project_tool_updates(
    messages: &[RequestMessage],
    tools: Option<&[ToolSchema]>,
    tool_update: Option<ToolUpdate>,
    history: Option<&ToolHistory>,
) -> ProjectedToolUpdates {
    if tool_update.is_none() {
        let immediate_tools = tools.map(|tools| {
            tools.iter().cloned().map(|tool| {
                if tool.defer_loading { tool.immediate() } else { tool }
            }).collect()
        });
        return ProjectedToolUpdates { messages: without_developer_messages(messages), tools: immediate_tools };
    }
    let tool_update = tool_update.expect("checked");
    let Some(history) = history else {
        return ProjectedToolUpdates { messages: without_developer_messages(messages), tools: tools.map(<[_]>::to_vec) };
    };

    let updates: HashMap<MessageId, Vec<ContentBlock>> = messages
        .iter()
        .filter_map(|message| {
            let durable = message.durable()?;
            (durable.role == MessageRole::Developer).then(|| (durable.id.clone(), durable.content.clone()))
        })
        .collect();
    if history.updates.iter().any(|update| !updates.contains_key(&update.message_id)) {
        return ProjectedToolUpdates { messages: without_developer_messages(messages), tools: tools.map(<[_]>::to_vec) };
    }

    let projected_history = if tool_update == ToolUpdate::AdditionOnly {
        rebase_addition_only_history(history, &updates)
    } else {
        history.clone()
    };
    let declarations = tool_declarations(&projected_history);
    let order = declaration_order(&projected_history);
    let update_ids: HashSet<&MessageId> = history.updates.iter().map(|update| &update.message_id).collect();
    let retained_update_ids: HashSet<&MessageId> = projected_history.updates.iter().map(|update| &update.message_id).collect();
    let mut offered: HashSet<String> = projected_history.tools.iter().filter(|tool| !tool.defer_loading).map(|tool| tool.name.clone()).collect();
    let mut projected_messages = Vec::new();

    for message in messages {
        if message.role() != MessageRole::Developer {
            projected_messages.push(message.clone());
            continue;
        }
        let Some(durable) = message.durable() else { continue };
        if !update_ids.contains(&durable.id) {
            continue;
        }
        let mut content = Vec::new();
        for block in &durable.content {
            match block {
                ContentBlock::ToolAddition { tool_name } => {
                    if retained_update_ids.contains(&durable.id)
                        && declarations.contains_key(tool_name)
                        && !offered.contains(tool_name)
                    {
                        offered.insert(tool_name.clone());
                        content.push(block.clone());
                    }
                }
                ContentBlock::ToolRemoval { tool_name } => {
                    if tool_update == ToolUpdate::InHistory && offered.remove(tool_name) {
                        content.push(block.clone());
                    }
                }
                _ => content.push(block.clone()),
            }
        }
        if !content.is_empty() {
            projected_messages.push(message.with_content(content));
        }
    }

    let mut tools_out = Vec::new();
    for name in order {
        if let Some(tool) = declarations.get(&name) {
            tools_out.push(tool.clone());
        }
    }
    ProjectedToolUpdates { messages: projected_messages, tools: Some(tools_out) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_attachment_attachment::units::u009a::AttachmentId;

    fn file_ref() -> FileAttachmentRef {
        FileAttachmentRef {
            attachment_id: AttachmentId::new("sha256:0123456789abcdef").unwrap(),
            name: "a.txt".into(),
            bytes: 3,
        }
    }

    #[test]
    fn file_handle_is_stable() {
        let text = file_handle_text(&file_ref(), Some("/tmp/a.txt"));
        assert!(text.contains("File \"a.txt\" (3 bytes, sha256:01234567)"));
        assert!(text.contains("verbatim read-only copy"));
    }
}
