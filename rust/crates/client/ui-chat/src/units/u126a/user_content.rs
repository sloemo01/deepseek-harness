//! Reusable user-message content: ordered attachments, bubble extras, references.

use crate::units::u115a::locale::t_with;
use dsh_ui_prelude::gpui::{AnyElement, App, IntoElement, ParentElement, Styled, div, px};
use dsh_ui_prelude::serde::{Deserialize, Serialize};
use dsh_ui_prelude::serde_json::Value;
use dsh_ui_prelude::{ActiveTheme, Locale, icon};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PreparedUserAttachment {
    Image { image: Value },
    File { file: PreparedUserFile },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedUserFile {
    pub name: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedUserContent {
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<PreparedUserAttachment>,
    #[serde(default)]
    pub extra_blocks: Vec<Value>,
    #[serde(default)]
    pub reference_labels: Vec<String>,
}

pub fn file_extension(path: &str) -> String {
    path.rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty())
        .map(|(_, extension)| extension.to_owned())
        .unwrap_or_default()
}

pub fn file_size_text(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes}B")
    } else if bytes < 10 * 1024 {
        format!("{:.1}KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 {
        format!("{}KB", bytes / 1024)
    } else {
        format!("{:.1}MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// Exact file-card metadata: uppercased extension clipped at 8 chars plus size,
/// omitting empty pieces before joining by one space.
pub fn user_file_meta(file: &PreparedUserFile) -> String {
    [
        file_extension(&file.name)
            .to_uppercase()
            .chars()
            .take(8)
            .collect::<String>(),
        file_size_text(file.bytes),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" ")
}

/// Whether the message bubble exists independently of its text content.
pub fn user_content_shows_bubble(content: &PreparedUserContent) -> bool {
    !content.text.is_empty() || !content.extra_blocks.is_empty()
}

pub fn user_reference_summary(labels: &[String], locale: Locale) -> Option<String> {
    if labels.is_empty() {
        return None;
    }
    let separator = t_with(locale, "message.referenceSeparator", &[]);
    t_with(
        locale,
        "message.referenceSummary",
        &[("labels", labels.join(&separator))],
    )
    .into()
}

/// Narrow slot facades for image loading and rich user text. Implementors are
/// owned by their feature lanes; this content assembly never creates them.
pub struct UserContentSlots {
    pub image: Option<Box<dyn Fn(&Value, bool, &App) -> AnyElement>>,
    pub text: Option<Box<dyn Fn(&str, bool, bool, &App) -> AnyElement>>,
}

impl Default for UserContentSlots {
    fn default() -> Self {
        Self {
            image: None,
            text: None,
        }
    }
}

pub fn render_user_content(
    content: &PreparedUserContent,
    interactive: bool,
    ellipsis: bool,
    slots: &UserContentSlots,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let compact_images = content.attachments.len() > 1;
    let mut stack = div().flex().flex_col().gap(px(8.0)).max_w(px(640.0));
    if !content.attachments.is_empty() {
        let mut row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .justify_end()
            .gap(px(6.0));
        for attachment in &content.attachments {
            match attachment {
                PreparedUserAttachment::Image { image } => {
                    row = row.child(
                        slots
                            .image
                            .as_ref()
                            .map(|render| render(image, compact_images, cx))
                            .unwrap_or_else(|| {
                                div()
                                    .size(px(64.0))
                                    .rounded(px(8.0))
                                    .bg(p.alias_bg_layer_2)
                                    .into_any_element()
                            }),
                    );
                }
                PreparedUserAttachment::File { file } => {
                    row = row.child(
                        div()
                            .w(px(240.0))
                            .min_h(px(64.0))
                            .px(px(12.0))
                            .py(px(8.0))
                            .rounded(px(10.0))
                            .bg(p.alias_bg_layer_2)
                            .border(px(0.5))
                            .border_color(p.alias_border_l1)
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                icon("file-outline")
                                    .size(24.0)
                                    .color(p.alias_label_secondary),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .text_size(px(13.0))
                                            .child(file.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .line_height(px(14.0))
                                            .text_color(p.alias_label_caption)
                                            .child(user_file_meta(file)),
                                    ),
                            ),
                    );
                }
            }
        }
        stack = stack.child(row);
    }
    if user_content_shows_bubble(content) {
        let mut bubble = div()
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(16.0))
            .bg(p.alias_bg_layer_2)
            .text_size(px(14.0))
            .line_height(px(22.0))
            .text_color(p.alias_label_primary);
        if let Some(render_text) = slots.text.as_ref() {
            bubble = bubble.child(render_text(&content.text, interactive, ellipsis, cx));
        } else {
            bubble = bubble.child(content.text.clone());
        }
        for block in &content.extra_blocks {
            bubble = bubble.child(
                div()
                    .mt(px(6.0))
                    .p(px(8.0))
                    .rounded(px(8.0))
                    .bg(p.alias_markdown_code_block)
                    .font_family("monospace")
                    .text_size(px(11.0))
                    .child(dsh_ui_prelude::serde_json::to_string_pretty(block).unwrap_or_default()),
            );
        }
        stack = stack.child(bubble);
    }
    if let Some(summary) = user_reference_summary(&content.reference_labels, locale) {
        stack = stack.child(
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(p.alias_label_tertiary)
                .child(summary),
        );
    }
    stack.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_uppercases_and_clips_extension_then_appends_size() {
        let file = PreparedUserFile {
            name: "notes.verylongext".into(),
            bytes: 1024,
        };
        assert_eq!(user_file_meta(&file), "VERYLONG 1.0KB");
        assert_eq!(
            user_file_meta(&PreparedUserFile {
                name: "LICENSE".into(),
                bytes: 10
            }),
            "10B"
        );
    }

    #[test]
    fn extra_blocks_force_a_bubble_even_when_text_is_empty() {
        assert!(user_content_shows_bubble(&PreparedUserContent {
            text: String::new(),
            attachments: vec![],
            extra_blocks: vec![Value::Null],
            reference_labels: vec![]
        }));
    }
}
