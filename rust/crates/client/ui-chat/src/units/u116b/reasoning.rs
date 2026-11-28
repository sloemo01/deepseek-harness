//! Assistant reasoning disclosure from `ReasoningRow.tsx`.

use dsh_ui_prelude::gpui::{
    AnyElement, App, ElementId, IntoElement, ParentElement, Styled, div, px,
};
use dsh_ui_prelude::{ActiveTheme, FluentBuilder, Locale, icon};

use crate::units::u115a::format::reasoning_text;
use crate::units::u115a::locale::t;
use crate::units::u115a::markdown_view::markdown_document;
use crate::units::u116b::controls::{RowCallback, action_control};

/// First physical line, without trimming.
pub fn first_line(text: &str) -> &str {
    match text.find('\n') {
        Some(newline) => &text[..newline],
        None => text,
    }
}

fn blank_paragraph_separator(text: &str, from: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut start = from;
    while start < bytes.len() {
        let first_end = if bytes[start] == b'\n' {
            start + 1
        } else if bytes[start] == b'\r' && bytes.get(start + 1) == Some(&b'\n') {
            start + 2
        } else {
            start += 1;
            continue;
        };
        let mut cursor = first_end;
        let mut repeats = 0usize;
        loop {
            let mut end = cursor;
            while matches!(bytes.get(end), Some(&byte) if byte == b'\t' || byte == b' ') {
                end += 1;
            }
            if bytes.get(end) == Some(&b'\n') {
                cursor = end + 1;
                repeats += 1;
            } else if bytes.get(end) == Some(&b'\r') && bytes.get(end + 1) == Some(&b'\n') {
                cursor = end + 2;
                repeats += 1;
            } else {
                break;
            }
        }
        if repeats > 0 {
            return Some((start, cursor));
        }
        start += 1;
    }
    None
}

/// First line of the latest paragraph whose first line has completed.
///
/// This is the streaming preview rule in the TypeScript row. Paragraph
/// separators are two or more line breaks and may carry horizontal whitespace
/// on their blank lines. Only non-empty trimmed first lines advance the summary.
pub fn latest_completed_paragraph_first_line(text: &str) -> String {
    let mut summary = String::new();
    let mut paragraph_start = 0usize;
    let mut search_from = 0usize;
    loop {
        let next = blank_paragraph_separator(text, search_from);
        let paragraph_end = match next {
            Some((start, _end)) => {
                // The source regex asks for the first `\n` inside the matched
                // separator; for CRLF that index is one after the `\r`.
                start + usize::from(text.as_bytes().get(start) == Some(&b'\r'))
            }
            None => text.len(),
        };
        if let Some(relative_newline) = text[paragraph_start..].find('\n') {
            let newline = paragraph_start + relative_newline;
            if newline <= paragraph_end {
                let candidate = text[paragraph_start..newline].trim();
                if !candidate.is_empty() {
                    summary.clear();
                    summary.push_str(candidate);
                }
            }
        }
        let Some((_start, end)) = next else {
            return summary;
        };
        paragraph_start = end;
        search_from = end;
    }
}

/// Prepared reasoning-row state independent of the widget toolkit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReasoningRowModel {
    pub raw_text: String,
    pub text: String,
    pub running: bool,
    pub expanded: bool,
    pub hidden: bool,
    pub summary: String,
    pub preview: bool,
}

/// Apply the exact preparation, hidden-signature, summary, and preview rules.
pub fn reasoning_row_model(
    raw_text: impl Into<String>,
    running: bool,
    expanded: bool,
    settled_reasoning_preview: bool,
) -> ReasoningRowModel {
    let raw_text = raw_text.into();
    let text = reasoning_text(&raw_text).to_owned();
    let hidden = text != raw_text && text.trim().is_empty();
    let summary_text = if running {
        latest_completed_paragraph_first_line(&text)
    } else {
        first_line(&text).to_owned()
    };
    let summary = summary_text.replace("**", "");
    let preview = !expanded && !summary.is_empty() && (running || settled_reasoning_preview);
    ReasoningRowModel {
        raw_text,
        text,
        running,
        expanded,
        hidden,
        summary,
        preview,
    }
}

/// Render the reasoning disclosure. `expanded_body` is the already-composed
/// reasoning body slot; when absent and the row is expanded, the unit falls
/// back to the package's native Markdown projection of the prepared text.
pub fn render_reasoning_row(
    key: &str,
    model: &ReasoningRowModel,
    _text_interaction_source: bool,
    expanded_body: Option<AnyElement>,
    toggle: RowCallback,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    if model.hidden {
        return div().into_any_element();
    }
    let palette = cx.theme().palette;
    let header_color = if model.running {
        palette.alias_label_deep_diving
    } else {
        palette.alias_label_secondary
    };
    let mut header = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(24.0))
        .overflow_hidden()
        .text_size(px(13.0))
        .line_height(px(20.0))
        .text_color(header_color)
        .child(div().flex_none().child(icon("think-outline").size(14.0)))
        .child(t(locale, "message.think"));
    if model.preview {
        header = header
            .child(
                div()
                    .flex_none()
                    .size(px(2.0))
                    .mx(px(8.0))
                    .rounded(px(1.0))
                    .bg(palette.alias_label_caption),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(palette.alias_label_tertiary)
                    .child(
                        div()
                            .overflow_hidden()
                            .text_ellipsis()
                            .when(model.running, |element| {
                                element.text_color(palette.alias_label_shimmer)
                            })
                            .child(model.summary.clone()),
                    ),
            );
    }
    let header = action_control(
        ElementId::Name(format!("reasoning-row-{key}").into()),
        header,
        toggle,
        cx,
    );
    let mut root = div().flex().flex_col().min_w_0().child(header);
    if !model.expanded {
        root = root.h(px(24.0));
    }
    if model.expanded {
        let body = expanded_body.unwrap_or_else(|| markdown_document(&model.text, None, cx));
        root = root.child(
            div()
                .min_w_0()
                .pt(px(4.0))
                .pb(px(4.0))
                .pl(px(22.0))
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(palette.alias_label_secondary)
                .child(body),
        );
    }
    root.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_line_is_physical() {
        assert_eq!(first_line("abc\ndef"), "abc");
        assert_eq!(first_line("abc"), "abc");
        assert_eq!(first_line("\nabc"), "");
    }

    #[test]
    fn streaming_preview_uses_latest_completed_paragraph() {
        assert_eq!(latest_completed_paragraph_first_line("one\nrest"), "one");
        assert_eq!(
            latest_completed_paragraph_first_line("one\n\nsecond\npartial"),
            "second"
        );
        assert_eq!(
            latest_completed_paragraph_first_line("one\n  \n\t\nsecond\nrest"),
            "second"
        );
        assert_eq!(
            latest_completed_paragraph_first_line("  \n\nreal\ntail"),
            "real"
        );
    }

    #[test]
    fn summary_removes_double_asterisks_and_signature_only_rows_hide() {
        let model = reasoning_row_model("**bold**\nrest", false, false, true);
        assert_eq!(model.summary, "bold");
        assert!(model.preview);
        let hidden = reasoning_row_model("<signature>secret", true, false, true);
        assert!(hidden.hidden);
    }
}
