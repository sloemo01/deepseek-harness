//! Content-block projection helpers shared by adapters and token accounting.

use std::collections::{HashMap, HashSet};

use crate::units::u085b::message::RequestMessage;
use crate::units::u085b::types::{
    ContentBlock, FileAttachmentRef, ImageAttachmentRef, ToolHistory, ToolSchema, ToolUpdate,
};

/// Execution-world path that model tools can use to read one normalized attachment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageAttachmentAccess {
    pub readonly_path: String,
}

/// Narrow attachment-store facade needed by image access resolution. The
/// integrating host implements this with the canonical attachment service.
pub trait ImageHostPathResolver: Send + Sync {
    fn image_host_path(&self, reference: &ImageAttachmentRef) -> Option<String>;
}

/// Bridge one attachment provider's host object location into the mounted tool
/// execution world without making this crate depend on either owning service.
pub fn resolve_image_attachment_access(
    attachments: &dyn ImageHostPathResolver,
    mut map_host_path: impl FnMut(&str) -> Option<String>,
    reference: &ImageAttachmentRef,
) -> Option<ImageAttachmentAccess> {
    let host_path = attachments.image_host_path(reference)?;
    let readonly_path = map_host_path(&host_path)?;
    Some(ImageAttachmentAccess { readonly_path })
}

fn quoted(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_owned())
}

fn digest8(id: impl AsRef<str>) -> String {
    const PREFIX: &str = "sha256:";
    let id = id.as_ref();
    let start = if id.starts_with(PREFIX) {
        PREFIX.len()
    } else {
        0
    };
    let end = (start + 8).min(id.len());
    id[start..end].to_owned()
}

fn image_identity(reference: &ImageAttachmentRef) -> String {
    match &reference.name {
        None => reference.attachment_id.to_string(),
        Some(name) => format!("{} ({})", quoted(name), reference.attachment_id),
    }
}

fn extension(
    media_type: dsh_attachment_attachment::units::u009a::types::ImageMediaType,
) -> &'static str {
    match media_type {
        dsh_attachment_attachment::units::u009a::types::ImageMediaType::Png => ".png",
        dsh_attachment_attachment::units::u009a::types::ImageMediaType::Jpeg => ".jpg",
        dsh_attachment_attachment::units::u009a::types::ImageMediaType::WebP => ".webp",
        dsh_attachment_attachment::units::u009a::types::ImageMediaType::Gif => ".gif",
    }
}

fn normalized_access_text(reference: &ImageAttachmentRef, readonly_path: &str) -> String {
    format!(
        " Normalized copy (read-only; may be resized or re-encoded): {} ({}x{}px, {}). Source dimensions, format, and byte size may differ. Copy to a writable path ending in {} before editing.",
        quoted(readonly_path),
        reference.width,
        reference.height,
        reference.media_type,
        extension(reference.media_type)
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
            ContentBlock::File { attachment, .. } => ContentBlock::Text {
                text: file_handle_text(attachment, resolve_path(attachment).as_deref()),
                extra: Default::default(),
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
                        extra: Default::default(),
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
                        extra: Default::default(),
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

#[derive(Clone, Default)]
struct OrderedToolMap {
    order: Vec<String>,
    values: HashMap<String, ToolSchema>,
}

impl OrderedToolMap {
    fn set(&mut self, tool: ToolSchema) {
        if !self.values.contains_key(&tool.name) {
            self.order.push(tool.name.clone());
        }
        self.values.insert(tool.name.clone(), tool);
    }

    fn remove(&mut self, name: &str) -> bool {
        let removed = self.values.remove(name).is_some();
        if removed {
            self.order.retain(|existing| existing != name);
        }
        removed
    }

    fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    fn values(self) -> Vec<ToolSchema> {
        let Self { order, values } = self;
        order
            .into_iter()
            .filter_map(|name| values.get(&name).cloned())
            .collect()
    }
}

fn tool_declarations(history: &ToolHistory) -> Vec<ToolSchema> {
    let mut declarations = OrderedToolMap::default();
    for tool in &history.tools {
        declarations.set(tool.clone());
    }
    for update in &history.updates {
        for tool in &update.additions {
            if !declarations.values.contains_key(&tool.name) {
                let mut deferred = tool.clone();
                deferred.defer_loading = Some(true);
                declarations.set(deferred);
            }
        }
    }
    declarations.values()
}
fn rebase_addition_only_history(
    history: &ToolHistory,
    messages: &HashMap<String, Vec<ContentBlock>>,
) -> ToolHistory {
    let mut available = OrderedToolMap::default();
    for tool in &history.tools {
        available.set(tool.clone());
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
                    ContentBlock::ToolAddition { tool_name, .. } => {
                        if let Some(tool) = additions.get(tool_name) {
                            available.set(strip_defer(tool.clone()));
                        }
                    }
                    ContentBlock::ToolRemoval { tool_name, .. } => {
                        reset = true;
                        available.remove(tool_name);
                    }
                    _ => {}
                }
            }
        }
        if reset {
            baseline = available.clone().values();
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
                ContentBlock::ToolAddition { tool_name, .. } => {
                    if retained_update_ids.contains(id)
                        && declaration_names.contains(tool_name)
                        && !offered.contains(tool_name)
                    {
                        offered.insert(tool_name.clone());
                        content.push(block.clone());
                    }
                }
                ContentBlock::ToolRemoval { tool_name, .. } => {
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

pub use crate::units::u085b::request_images::{
    offloaded_image_prefix_count, request_image_budget_failure, required_image_offload,
    unique_request_image_refs,
};
