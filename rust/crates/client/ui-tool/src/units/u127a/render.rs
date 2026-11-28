//! Native GPUI render adapters for Tool rows and their structured cards.
//!
//! The derivations in `row`, `cards`, `details`, and `ask` stay platform-neutral;
//! this module is the only GPUI-facing layer. Geometry and colors mirror the
//! source CSS variables through the shared native theme tokens.

use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    AnyElement, App, Div, FontWeight, MouseButton, SharedString, Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, FocusRing, icon, metrics::radius};

use crate::units::u127a::ask::AskQuestionCardModel;
use crate::units::u127a::cards::{
    DiffCardModel, DiffHunk, ImageCardModel, ReadCardModel, SearchCardModel, SearchCardProps,
    TerminalCardModel, WebCardModelProps, localize_terminal_card_model, terminal_exit_label,
};
use crate::units::u127a::details::{DetailBadge, ToolDetailItem, ToolDetailsModel};
use crate::units::u127a::row::{
    FILE_TARGET_MOVE, FILE_TARGET_SEPARATOR, ToolRowFileTarget, ToolRowState, ToolRowVariant,
    format_tool_body,
};
use crate::units::u127a::types::{TranslateFn, tr, trp};

/// User-action callbacks owned by the host composition.
#[derive(Clone, Default)]
pub struct ToolRowActions {
    pub toggle: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub open_file: Option<Rc<dyn Fn(String, Option<usize>, &mut Window, &mut App)>>,
    pub inspect: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub open_url: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub panel: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

/// Complete native render input corresponding to `ToolRowProps`.
#[derive(Clone)]
pub struct ToolRowRenderModel {
    pub variant: ToolRowVariant,
    pub tool_name: Option<String>,
    pub title: String,
    pub summary: String,
    pub summary_suffix: Option<String>,
    pub body_raw: Option<String>,
    pub output: Option<String>,
    pub ask_question: Option<AskQuestionCardModel>,
    pub error_summary: Option<String>,
    pub terminal: Option<TerminalCardModel>,
    pub diff: Option<DiffCardModel>,
    pub read: Option<ReadCardModel>,
    pub image: Option<ImageCardModel>,
    pub search: Option<SearchCardModel>,
    pub web: Option<WebCardModelProps>,
    pub details: Option<ToolDetailsModel>,
    pub state: ToolRowState,
    pub file_path: Option<String>,
    pub file_path_line: Option<usize>,
    pub file_targets: Option<Vec<ToolRowFileTarget>>,
    pub href: Option<String>,
    pub expanded: bool,
}

fn icon_name(variant: ToolRowVariant) -> &'static str {
    match variant {
        ToolRowVariant::Search => "search-outline",
        ToolRowVariant::Read => "browse-outline",
        ToolRowVariant::Bash => "api-outline",
        ToolRowVariant::Write | ToolRowVariant::Edit => "edit-outline",
        ToolRowVariant::Code => "code-outline",
        ToolRowVariant::Others => "sparkle",
    }
}

/// Visually hidden run-state label for color-only running and settlement cues.
pub fn state_status(state: ToolRowState, t: &TranslateFn<'_>) -> Option<String> {
    match state {
        ToolRowState::Preparing => Some(tr(t, "row.preparing")),
        ToolRowState::Running => Some(tr(t, "row.running")),
        ToolRowState::Error => Some(tr(t, "row.failed")),
        ToolRowState::Stopped => Some(tr(t, "row.stopped")),
        ToolRowState::Ok => None,
    }
}

fn content_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let body = text.strip_suffix('\n').unwrap_or(text);
    body.split('\n').collect()
}

/// Count displayed additions and deletions with a line-level longest-common-subsequence diff.
pub fn diff_totals(diffs: &[DiffHunk]) -> (usize, usize) {
    let mut added = 0;
    let mut removed = 0;
    for diff in diffs {
        let old = content_lines(diff.old_text.as_deref().unwrap_or(""));
        let new = content_lines(&diff.new_text);
        // Exact small-file LCS; large fragments conservatively count a whole replacement,
        // matching the primitive's bounded edit-search posture.
        if old.len().saturating_mul(new.len()) > 65_536 {
            removed += old.len();
            added += new.len();
            continue;
        }
        let mut dp = vec![vec![0_usize; new.len() + 1]; old.len() + 1];
        for i in (0..old.len()).rev() {
            for j in (0..new.len()).rev() {
                dp[i][j] = if old[i] == new[j] {
                    dp[i + 1][j + 1] + 1
                } else {
                    dp[i + 1][j].max(dp[i][j + 1])
                };
            }
        }
        let common = dp[0][0];
        removed += old.len() - common;
        added += new.len() - common;
    }
    (added, removed)
}

fn label_text(text: impl Into<String>, color: dsh_ui_prelude::gpui::Rgba, size: f32) -> Div {
    div()
        .text_size(px(size))
        .text_color(color)
        .child(SharedString::from(text.into()))
}

fn badge_element(badge: &DetailBadge, cx: &App) -> Div {
    let p = cx.theme().palette;
    let color = match badge.tone.as_str() {
        "info" => p.alias_state_business_primary,
        "success" => p.alias_state_success_primary,
        "warning" => p.alias_state_warn_primary,
        "error" => p.alias_state_error_primary,
        _ => p.alias_label_caption,
    };
    div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .text_size(px(12.0))
        .text_color(color)
        .child(
            div()
                .w(px(5.0))
                .h(px(5.0))
                .rounded(px(radius::PILL))
                .bg(color),
        )
        .child(SharedString::from(badge.label.clone()))
}

/// Render the localized exit-status capsule.
pub fn exit_code_badge(label: &str, cx: &App) -> Div {
    let p = cx.theme().palette;
    div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .ml(px(8.0))
        .text_size(px(12.0))
        .text_color(p.alias_state_error_primary)
        .child(
            div()
                .w(px(4.0))
                .h(px(4.0))
                .rounded(px(radius::PILL))
                .bg(p.alias_state_error_primary),
        )
        .child(SharedString::from(label.to_string()))
}

/// Render an answered or unanswered ask-user transcript card.
pub fn ask_question_card(card: &AskQuestionCardModel, cx: &App) -> Div {
    let p = cx.theme().palette;
    let mut root = div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .max_h(px(360.0))
        .overflow_hidden()
        .m(px(4.0))
        .ml(px(4.0))
        .py(px(16.0))
        .px(px(20.0))
        .border(px(0.5))
        .border_color(p.alias_border_l1)
        .rounded(px(radius::LG))
        .bg(p.alias_bg_base);
    match card {
        AskQuestionCardModel::Answered {
            questions,
            skipped_label,
        } => {
            for question in questions {
                let mut item = div().flex().flex_col().gap(px(2.0)).min_w_0();
                item = item.child(
                    div()
                        .text_size(px(14.0))
                        .line_height(px(24.0))
                        .text_color(p.alias_label_tertiary)
                        .child(SharedString::from(question.question.clone())),
                );
                if question.answers.is_empty() {
                    item = item.child(
                        div()
                            .text_size(px(14.0))
                            .line_height(px(24.0))
                            .text_color(p.alias_label_tertiary)
                            .child(SharedString::from(skipped_label.clone())),
                    );
                } else {
                    for answer in &question.answers {
                        item = item.child(
                            div()
                                .text_size(px(14.0))
                                .line_height(px(24.0))
                                .text_color(p.alias_label_primary)
                                .child(SharedString::from(answer.clone())),
                        );
                    }
                }
                root = root.child(item);
            }
        }
        AskQuestionCardModel::Unanswered { questions, verdict } => {
            root = root.child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(24.0))
                    .text_color(p.alias_label_primary)
                    .child(SharedString::from(verdict.clone())),
            );
            let mut list = div().flex().flex_col().gap(px(8.0)).pl(px(20.0));
            for question in questions {
                list = list.child(
                    div()
                        .text_size(px(14.0))
                        .line_height(px(24.0))
                        .text_color(p.alias_label_tertiary)
                        .child(SharedString::from(format!("• {}", question.question))),
                );
            }
            root = root.child(list);
        }
    }
    root
}

fn render_detail_item(item: &ToolDetailItem, compact: bool, depth: usize, cx: &App) -> Div {
    let p = cx.theme().palette;
    let mut root = div()
        .flex()
        .flex_col()
        .py(px(if compact { 6.0 } else { 10.0 }))
        .px(px(if compact { 10.0 } else { 14.0 }))
        .border_t(px(0.5))
        .border_color(p.alias_border_l2);
    let mut heading = div().flex().items_center().gap(px(8.0)).flex_wrap();
    if let Some(change) = &item.change {
        let (glyph, color) = match change.value.as_str() {
            "added" => ("+", p.alias_state_success_primary),
            "removed" => ("−", p.alias_state_error_primary),
            _ => ("•", p.alias_label_tertiary),
        };
        heading = heading.child(
            div()
                .w(px(14.0))
                .h(px(18.0))
                .text_size(px(16.0))
                .line_height(px(18.0))
                .text_color(color)
                .child(glyph),
        );
    } else if let Some(status) = &item.status {
        let glyph = match status.value.as_str() {
            "completed" => "✓",
            "in_progress" => "◐",
            _ => "□",
        };
        heading = heading.child(
            div()
                .w(px(14.0))
                .text_size(px(14.0))
                .text_color(p.alias_label_tertiary)
                .child(glyph),
        );
    }
    let mut text = div().flex_1().min_w_0();
    if let Some(title) = &item.title {
        let mut title_text = div()
            .text_size(px(13.0))
            .line_height(px(18.0))
            .text_color(
                if item
                    .change
                    .as_ref()
                    .is_some_and(|change| change.value == "removed")
                {
                    p.alias_label_tertiary
                } else {
                    p.alias_label_secondary
                },
            )
            .child(SharedString::from(title.clone()));
        if item
            .change
            .as_ref()
            .is_some_and(|change| change.value == "removed")
        {
            title_text = title_text.line_through();
        }
        text = text.child(title_text);
    }
    if let Some(subtitle) = &item.subtitle {
        text = text.child(
            div()
                .mt(px(3.0))
                .text_size(px(12.0))
                .text_color(p.alias_label_tertiary)
                .child(SharedString::from(subtitle.clone())),
        );
    }
    heading = heading.child(text);
    if let Some(status) = &item.status {
        heading = heading.child(
            div()
                .ml_auto()
                .text_size(px(12.0))
                .text_color(p.alias_label_caption)
                .child(SharedString::from(status.label.clone())),
        );
    }
    if let Some(badge) = &item.badge {
        heading = heading.child(badge_element(badge, cx));
    }
    if item.title.is_some()
        || item.subtitle.is_some()
        || item.status.is_some()
        || item.badge.is_some()
    {
        root = root.child(heading);
    }
    if let Some(previous) = &item.previous_status {
        root = root.child(
            div()
                .mt(px(2.0))
                .text_size(px(12.0))
                .text_color(p.alias_label_tertiary)
                .child(SharedString::from(previous.clone())),
        );
    }
    if let Some(description) = &item.description {
        root = root.child(
            div()
                .mt(px(4.0))
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(p.alias_label_secondary)
                .child(SharedString::from(description.clone())),
        );
    }
    if !item.fields.is_empty() {
        let mut fields = div().flex().flex_col().gap(px(4.0)).mt(px(6.0));
        for field in &item.fields {
            fields = fields.child(
                div()
                    .flex()
                    .gap(px(12.0))
                    .child(
                        div()
                            .w(px(88.0))
                            .flex_none()
                            .text_size(px(12.0))
                            .text_color(p.alias_label_caption)
                            .child(SharedString::from(field.label.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.0))
                            .text_color(p.alias_label_secondary)
                            .child(SharedString::from(field.value.clone())),
                    ),
            );
        }
        root = root.child(fields);
    }
    if let Some(lines) = &item.lines {
        let mut list = div().flex().flex_col().mt(px(5.0));
        for line in lines {
            list = list.child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_label_secondary)
                    .child(SharedString::from(line.clone())),
            );
        }
        root = root.child(list);
    }
    if let Some(markdown) = &item.markdown {
        root = root.child(
            div()
                .mt(px(6.0))
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(p.alias_label_secondary)
                .child(SharedString::from(markdown.clone())),
        );
    }
    if let Some(code) = &item.code {
        root = root.child(render_code_surface(
            &code.text,
            code.language.as_deref(),
            cx,
        ));
    }
    if let Some(groups) = &item.groups {
        if depth < 6 {
            for group in groups {
                let mut nested = div()
                    .mt(px(7.0))
                    .pl(px(10.0))
                    .border_l(px(0.5))
                    .border_color(p.alias_border_l2);
                nested = nested.child(
                    div()
                        .mb(px(3.0))
                        .text_size(px(12.0))
                        .text_color(p.alias_label_caption)
                        .child(SharedString::from(group.label.clone())),
                );
                for child in &group.items {
                    nested = nested.child(render_detail_item(child, true, depth + 1, cx));
                }
                root = root.child(nested);
            }
        }
    }
    root
}

/// Render a read-only detail list exactly in the source card geometry.
pub fn tool_details(model: &ToolDetailsModel, cx: &App) -> Div {
    let p = cx.theme().palette;
    let compact = model.compact == Some(true);
    let mut root = div()
        .flex()
        .flex_col()
        .m(px(4.0))
        .ml(px(4.0))
        .border(px(0.5))
        .border_color(p.alias_border_l1)
        .rounded(px(radius::LG))
        .bg(p.alias_markdown_code_block)
        .text_color(p.alias_label_secondary)
        .overflow_hidden();
    if let Some(caption) = &model.caption {
        root = root.child(
            div()
                .py(px(if compact { 6.0 } else { 10.0 }))
                .pb(px(if compact { 4.0 } else { 6.0 }))
                .px(px(if compact { 10.0 } else { 14.0 }))
                .text_size(px(12.0))
                .text_color(p.alias_label_caption)
                .child(SharedString::from(caption.clone())),
        );
    }
    let mut list = div().flex().flex_col().max_h(px(320.0)).overflow_hidden();
    if model.items.is_empty() {
        if let Some(empty) = &model.empty {
            list = list.child(
                div()
                    .py(px(if compact { 6.0 } else { 10.0 }))
                    .px(px(if compact { 10.0 } else { 14.0 }))
                    .text_size(px(13.0))
                    .text_color(p.alias_label_tertiary)
                    .child(SharedString::from(empty.clone())),
            );
        }
    } else {
        for item in &model.items {
            list = list.child(render_detail_item(item, compact, 0, cx));
        }
    }
    root = root.child(list);
    if let Some(unchanged) = &model.unchanged {
        let mut section = div().border_t(px(0.5)).border_color(p.alias_border_l2);
        section = section.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .py(px(9.0))
                .px(px(14.0))
                .text_size(px(12.0))
                .text_color(p.alias_label_tertiary)
                .child(
                    icon("chevron-right-outline")
                        .size(12.0)
                        .color(p.alias_label_tertiary),
                )
                .child(SharedString::from(unchanged.label.clone())),
        );
        for item in &unchanged.items {
            section = section.child(render_detail_item(item, true, 0, cx));
        }
        root = root.child(section);
    }
    root
}

fn render_code_surface(text: &str, lang: Option<&str>, cx: &App) -> Div {
    let p = cx.theme().palette;
    let mut body = div()
        .flex()
        .flex_col()
        .mt(px(6.0))
        .border(px(0.5))
        .border_color(p.alias_border_l1)
        .rounded(px(radius::LG))
        .bg(p.alias_markdown_code_block)
        .overflow_hidden();
    if let Some(lang) = lang {
        body = body.child(
            div()
                .h(px(28.0))
                .px(px(12.0))
                .flex()
                .items_center()
                .border_b(px(0.5))
                .border_color(p.alias_border_l2)
                .text_size(px(11.0))
                .text_color(p.alias_label_caption)
                .child(SharedString::from(lang.to_string())),
        );
    }
    body.child(
        div()
            .p(px(12.0))
            .max_h(px(220.0))
            .overflow_hidden()
            .text_size(px(12.0))
            .line_height(px(18.0))
            .font_family("monospace")
            .text_color(p.alias_label_secondary)
            .child(SharedString::from(text.to_string())),
    )
}

/// Render a terminal card in the shared native card geometry.
pub fn terminal_card(model: &TerminalCardModel, t: &TranslateFn<'_>, cx: &App) -> Div {
    let p = cx.theme().palette;
    let localized = localize_terminal_card_model(model, t);
    let mut root = div()
        .flex()
        .flex_col()
        .m(px(4.0))
        .ml(px(4.0))
        .border(px(0.5))
        .border_color(p.alias_border_l1)
        .rounded(px(radius::LG))
        .bg(p.alias_markdown_code_block)
        .overflow_hidden();
    let state_color = if model.card.running {
        p.alias_state_business_primary
    } else if crate::units::u127a::cards::terminal_failed(model) {
        p.alias_state_error_primary
    } else {
        p.alias_state_success_primary
    };
    let prompt = localized
        .card
        .cwd
        .as_deref()
        .and_then(|cwd| cwd.trim_end_matches(['/', '\\']).split(['/', '\\']).last())
        .filter(|segment| !segment.is_empty())
        .unwrap_or("$");
    root = root.child(
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .min_h(px(36.0))
            .px(px(12.0))
            .border_b(px(0.5))
            .border_color(p.alias_border_l2)
            .child(
                div()
                    .w(px(7.0))
                    .h(px(7.0))
                    .rounded(px(radius::PILL))
                    .bg(state_color),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .font_family("monospace")
                    .text_color(p.alias_label_caption)
                    .child(SharedString::from(format!("{prompt} $"))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.0))
                    .font_family("monospace")
                    .text_color(p.alias_label_secondary)
                    .child(SharedString::from(localized.command.clone())),
            ),
    );
    let output = localized.card.output.clone().unwrap_or_default();
    let output = if output.is_empty() && !model.card.running {
        tr(t, "terminal.noOutput")
    } else {
        output
    };
    if !output.is_empty() || model.card.running {
        root = root.child(
            div()
                .p(px(12.0))
                .max_h(px(224.0))
                .overflow_hidden()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .font_family("monospace")
                .text_color(p.alias_label_secondary)
                .child(SharedString::from(output)),
        );
    }
    root
}

/// Render a line-numbered read result.
pub fn read_card(model: &ReadCardModel, cx: &App) -> Div {
    let p = cx.theme().palette;
    let mut root = div()
        .flex()
        .flex_col()
        .m(px(4.0))
        .ml(px(4.0))
        .border(px(0.5))
        .border_color(p.alias_border_l1)
        .rounded(px(radius::LG))
        .bg(p.alias_markdown_code_block)
        .overflow_hidden();
    root = root.child(
        div()
            .flex()
            .items_center()
            .min_h(px(32.0))
            .px(px(12.0))
            .border_b(px(0.5))
            .border_color(p.alias_border_l2)
            .text_size(px(12.0))
            .text_color(p.alias_label_caption)
            .child(SharedString::from(model.label.clone())),
    );
    let mut lines = div()
        .flex()
        .flex_col()
        .p(px(8.0))
        .max_h(px(260.0))
        .overflow_hidden();
    let digits = model
        .lines
        .iter()
        .map(|line| line.number.to_string().len())
        .max()
        .unwrap_or(3)
        .max(3);
    for line in &model.lines {
        lines = lines.child(
            div()
                .flex()
                .gap(px(12.0))
                .min_h(px(18.0))
                .child(
                    div()
                        .w(px((digits * 8) as f32))
                        .flex_none()
                        .text_right()
                        .text_size(px(12.0))
                        .font_family("monospace")
                        .text_color(p.alias_label_caption)
                        .child(SharedString::from(line.number.to_string())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .font_family("monospace")
                        .text_color(p.alias_label_secondary)
                        .child(SharedString::from(line.text.clone())),
                ),
        );
    }
    root.child(lines)
}

/// Render file mutation diffs with path, added, removed, and context rows.
pub fn diff_card(model: &DiffCardModel, cx: &App) -> Div {
    let p = cx.theme().palette;
    let root = div()
        .flex()
        .flex_col()
        .m(px(4.0))
        .ml(px(4.0))
        .border(px(0.5))
        .border_color(p.alias_border_l1)
        .rounded(px(radius::LG))
        .bg(p.alias_markdown_code_block)
        .overflow_hidden();
    let mut body = div()
        .flex()
        .flex_col()
        .p(px(8.0))
        .max_h(px(260.0))
        .overflow_hidden();
    for diff in &model.card.diffs {
        body = body.child(
            div()
                .py(px(3.0))
                .text_size(px(12.0))
                .font_family("monospace")
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.alias_label_caption)
                .child(SharedString::from(diff.path.clone())),
        );
        let old = content_lines(diff.old_text.as_deref().unwrap_or(""));
        let new = content_lines(&diff.new_text);
        // Native adapter uses the same head-line presentation facts as the model;
        // exact hunk minimization is a shared primitive concern, but replacement
        // ordering and colors are preserved here.
        for line in old {
            body = body.child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .font_family("monospace")
                    .text_color(p.alias_state_error_primary)
                    .bg(p.alias_file_diff_deleted_bg)
                    .child(SharedString::from(format!("- {line}"))),
            );
        }
        for line in new {
            body = body.child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .font_family("monospace")
                    .text_color(p.alias_state_success_primary)
                    .bg(p.alias_file_diff_added_bg)
                    .child(SharedString::from(format!("+ {line}"))),
            );
        }
    }
    root.child(body)
}

/// Render a grep/glob result card and its capped-search recovery footer.
pub fn search_card(model: &SearchCardModel, t: &TranslateFn<'_>, cx: &App) -> Div {
    let p = cx.theme().palette;
    let mut root = div().flex().flex_col();
    let mut card = div()
        .flex()
        .flex_col()
        .m(px(4.0))
        .ml(px(4.0))
        .border(px(0.5))
        .border_color(p.alias_border_l1)
        .rounded(px(radius::LG))
        .bg(p.alias_markdown_code_block)
        .overflow_hidden();
    match &model.card {
        SearchCardProps::Matches {
            files,
            truncated,
            total,
        } => {
            let mut body = div()
                .flex()
                .flex_col()
                .p(px(8.0))
                .max_h(px(260.0))
                .overflow_hidden();
            if files.is_empty() {
                body = body.child(label_text(
                    tr(t, "search.noResults"),
                    p.alias_label_tertiary,
                    12.0,
                ));
            }
            for file in files {
                body = body.child(
                    div()
                        .mt(px(4.0))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.alias_label_caption)
                        .child(SharedString::from(file.path.clone())),
                );
                for found in &file.matches {
                    body = body.child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .w(px(42.0))
                                    .text_right()
                                    .text_size(px(11.0))
                                    .font_family("monospace")
                                    .text_color(p.alias_label_caption)
                                    .child(SharedString::from(found.line_number.to_string())),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(12.0))
                                    .line_height(px(18.0))
                                    .font_family("monospace")
                                    .text_color(p.alias_label_secondary)
                                    .child(SharedString::from(found.line.clone())),
                            ),
                    );
                }
            }
            if *truncated {
                body = body.child(label_text(
                    trp(
                        t,
                        "search.matches.truncated",
                        &[
                            ("shown", files.len().to_string()),
                            ("total", total.to_string()),
                            ("files", files.len().to_string()),
                        ],
                    ),
                    p.alias_label_tertiary,
                    11.0,
                ));
            }
            card = card.child(body);
        }
        SearchCardProps::Paths {
            paths,
            truncated,
            total,
        } => {
            let mut body = div()
                .flex()
                .flex_col()
                .p(px(8.0))
                .max_h(px(260.0))
                .overflow_hidden();
            if paths.is_empty() {
                body = body.child(label_text(
                    tr(t, "search.noResults"),
                    p.alias_label_tertiary,
                    12.0,
                ));
            }
            for path in paths {
                body = body.child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .font_family("monospace")
                        .text_color(p.alias_label_secondary)
                        .child(SharedString::from(path.clone())),
                );
            }
            if *truncated {
                body = body.child(label_text(
                    trp(
                        t,
                        "search.paths.truncated",
                        &[
                            ("shown", paths.len().to_string()),
                            ("total", total.to_string()),
                        ],
                    ),
                    p.alias_label_tertiary,
                    11.0,
                ));
            }
            card = card.child(body);
        }
    }
    root = root.child(card);
    if let Some(recovery) = &model.recovery {
        root = root.child(
            div()
                .m(px(4.0))
                .ml(px(4.0))
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(p.alias_label_tertiary)
                .child(SharedString::from(recovery.clone())),
        );
    }
    root
}

/// Render a web search or fetch card.
pub fn web_card(model: &WebCardModelProps, t: &TranslateFn<'_>, cx: &App) -> Div {
    let p = cx.theme().palette;
    let mut root = div()
        .flex()
        .flex_col()
        .m(px(4.0))
        .ml(px(4.0))
        .border(px(0.5))
        .border_color(p.alias_border_l1)
        .rounded(px(radius::LG))
        .bg(p.alias_markdown_code_block)
        .overflow_hidden();
    match model {
        WebCardModelProps::Search {
            answer,
            sources,
            truncated,
        } => {
            if let Some(answer) = answer {
                root = root.child(
                    div()
                        .p(px(12.0))
                        .border_b(px(0.5))
                        .border_color(p.alias_border_l2)
                        .text_size(px(13.0))
                        .line_height(px(20.0))
                        .text_color(p.alias_label_secondary)
                        .child(SharedString::from(answer.clone())),
                );
            }
            let mut list = div().flex().flex_col().p(px(8.0));
            if sources.is_empty() {
                list = list.child(label_text(
                    tr(t, "web.noResults"),
                    p.alias_label_tertiary,
                    12.0,
                ));
            }
            for (index, source) in sources.iter().enumerate() {
                let mut item = div().flex().flex_col().py(px(5.0));
                item = item.child(div().text_size(px(12.0)).text_color(p.alias_link).child(
                    SharedString::from(format!(
                        "[{}] {}",
                        index + 1,
                        source.title.clone().unwrap_or_else(|| source.url.clone())
                    )),
                ));
                if let Some(snippet) = &source.snippet {
                    item = item.child(
                        div()
                            .mt(px(2.0))
                            .text_size(px(12.0))
                            .line_height(px(17.0))
                            .text_color(p.alias_label_tertiary)
                            .child(SharedString::from(snippet.clone())),
                    );
                }
                list = list.child(item);
            }
            if *truncated {
                list = list.child(label_text(
                    tr(t, "web.sourcesTruncated"),
                    p.alias_label_tertiary,
                    11.0,
                ));
            }
            root = root.child(list);
        }
        WebCardModelProps::Fetch {
            url,
            status_code,
            truncated,
        } => {
            root = root.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(12.0))
                    .py(px(9.0))
                    .border_b(px(0.5))
                    .border_color(p.alias_border_l2)
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(p.alias_label_caption)
                            .child(SharedString::from(format!(
                                "{} {status_code}",
                                tr(t, "web.http")
                            ))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(p.alias_link)
                            .child(SharedString::from(url.clone())),
                    ),
            );
            if *truncated {
                root = root.child(
                    div()
                        .p(px(12.0))
                        .text_size(px(12.0))
                        .text_color(p.alias_label_tertiary)
                        .child(SharedString::from(tr(t, "web.contentTruncated"))),
                );
            }
        }
    }
    root
}

/// Render an image card fallback surface. Gallery pixels belong to the
/// attachment slot integration; this adapter preserves path, dimensions, and
/// appended text exactly when no slot renderer exists in this ownership unit.
pub fn image_card(model: &ImageCardModel, t: &TranslateFn<'_>, cx: &App) -> Div {
    let p = cx.theme().palette;
    let mut root = div().flex().flex_col().m(px(4.0)).ml(px(4.0));
    let mut meta = div()
        .mt(px(4.0))
        .text_size(px(12.0))
        .font_family("monospace")
        .text_color(p.alias_label_tertiary);
    meta = meta.child(div().child(SharedString::from(model.path.clone())));
    for image in &model.images {
        let attachment = &image.attachment;
        let text = if let Some(original) = &attachment.original_dimensions {
            trp(
                t,
                "row.imageSizeDownscaled",
                &[
                    ("width", attachment.width.to_string()),
                    ("height", attachment.height.to_string()),
                    ("originalWidth", original.width.to_string()),
                    ("originalHeight", original.height.to_string()),
                    ("bytes", attachment.bytes.to_string()),
                ],
            )
        } else {
            trp(
                t,
                "row.imageSize",
                &[
                    ("width", attachment.width.to_string()),
                    ("height", attachment.height.to_string()),
                    ("bytes", attachment.bytes.to_string()),
                ],
            )
        };
        meta = meta.child(div().child(SharedString::from(text)));
    }
    root = root.child(meta);
    if let Some(extra) = &model.extra_text {
        root = root.child(
            div()
                .mt(px(4.0))
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(p.alias_label_tertiary)
                .child(SharedString::from(extra.clone())),
        );
    }
    root
}

fn io_section(label: &str, text: &str, error: bool, cx: &App) -> Div {
    let p = cx.theme().palette;
    div()
        .flex()
        .gap(px(14.0))
        .px(px(16.0))
        .py(px(12.0))
        .max_h(px(150.0))
        .overflow_hidden()
        .child(
            div()
                .w(px(42.0))
                .flex_none()
                .text_size(px(12.0))
                .font_family("monospace")
                .text_color(p.alias_label_caption)
                .child(SharedString::from(label.to_string())),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .font_family("monospace")
                .text_color(if error {
                    p.alias_state_error_primary
                } else {
                    p.alias_label_secondary
                })
                .child(SharedString::from(text.to_string())),
        )
}

fn io_card(
    input: Option<&str>,
    output: Option<&str>,
    error: bool,
    t: &TranslateFn<'_>,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let mut card = div()
        .flex()
        .flex_col()
        .m(px(4.0))
        .ml(px(4.0))
        .border(px(0.5))
        .border_color(p.alias_border_l1)
        .rounded(px(radius::LG))
        .bg(p.alias_markdown_code_block)
        .overflow_hidden();
    if let Some(input) = input {
        card = card.child(io_section(&tr(t, "row.input"), input, false, cx));
    }
    if input.is_some() && output.is_some() {
        card = card.child(div().h(px(0.5)).bg(p.alias_border_l2));
    }
    if let Some(output) = output {
        card = card.child(io_section(&tr(t, "row.output"), output, error, cx));
    }
    card
}

/// Render one localized tool summary and its lazily mounted result card.
pub fn tool_row(
    model: &ToolRowRenderModel,
    actions: &ToolRowActions,
    t: &TranslateFn<'_>,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let terminal_body = model.terminal.as_ref();
    let card_present = model.ask_question.is_some()
        || terminal_body.is_some()
        || model.diff.is_some()
        || model.read.is_some()
        || model.image.is_some()
        || model.search.is_some()
        || model.web.is_some()
        || model.details.is_some();
    let expandable = model.state != ToolRowState::Preparing
        && (model.body_raw.is_some() || model.output.is_some() || card_present);
    let open = model.expanded && expandable;
    let normal_summary = terminal_body
        .and_then(|terminal| localize_terminal_card_model(terminal, t).description)
        .or_else(|| {
            if open {
                model
                    .details
                    .as_ref()
                    .and_then(|details| details.expanded_summary.clone())
                    .or_else(|| Some(model.summary.clone()))
            } else {
                Some(model.summary.clone())
            }
        })
        .unwrap_or_default();
    let exit_label = terminal_exit_label(terminal_body, t);
    let failure_line = if model.state == ToolRowState::Error && exit_label.is_none() {
        model.error_summary.clone().or(Some(normal_summary.clone()))
    } else {
        None
    };
    let summary_text = failure_line.unwrap_or(normal_summary);
    let running = matches!(model.state, ToolRowState::Running | ToolRowState::Preparing);
    let settled_with_cue = matches!(model.state, ToolRowState::Error | ToolRowState::Stopped);
    let suffix = if settled_with_cue {
        None
    } else {
        model.summary_suffix.clone()
    };
    let totals = if settled_with_cue {
        None
    } else {
        model
            .diff
            .as_ref()
            .map(|diff| diff_totals(&diff.card.diffs))
    };

    let row_color = match model.state {
        ToolRowState::Error if exit_label.is_none() => p.alias_state_error_primary,
        ToolRowState::Stopped if exit_label.is_none() => p.alias_state_warn_label,
        _ if running => p.alias_label_secondary,
        _ => p.alias_label_tertiary,
    };
    let mut header = div()
        .flex()
        .items_center()
        .h(px(24.0))
        .min_w_0()
        .text_color(row_color);
    header = header.child(
        div()
            .flex_none()
            .w(px(16.0))
            .h(px(16.0))
            .mr(px(6.0))
            .flex()
            .items_center()
            .justify_center()
            .child(if open && expandable {
                icon("chevron-up-outline").size(14.0).color(row_color)
            } else {
                icon(icon_name(model.variant)).size(14.0).color(row_color)
            }),
    );
    header = header.child(
        div()
            .flex_none()
            .text_size(px(13.0))
            .line_height(px(24.0))
            .font_weight(
                if model
                    .tool_name
                    .as_deref()
                    .is_some_and(|name| name.starts_with("cordis_"))
                {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                },
            )
            .child(SharedString::from(model.title.clone())),
    );
    if !summary_text.is_empty() {
        header = header.child(
            div()
                .flex_none()
                .w(px(2.0))
                .h(px(2.0))
                .rounded(px(1.0))
                .mx(px(8.0))
                .bg(p.alias_label_caption),
        );
        let can_open_file = model.file_path.is_some()
            && actions.open_file.is_some()
            && !settled_with_cue
            && exit_label.is_none();
        let can_open_url = model.href.is_some() && actions.open_url.is_some() && !settled_with_cue;
        if can_open_file || can_open_url {
            let link_body = || {
                div()
                    .flex_none()
                    .min_w_0()
                    .truncate()
                    .underline()
                    .cursor_pointer()
                    .text_size(px(13.0))
                    .line_height(px(24.0))
                    .text_color(row_color)
                    .child(SharedString::from(summary_text.clone()))
            };
            let link: AnyElement = if let (Some(path), Some(open_file)) =
                (model.file_path.clone(), actions.open_file.clone())
            {
                let line = model.file_path_line;
                link_body()
                    .id(SharedString::from(format!("tool-file-link-{path}")))
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        open_file(path.clone(), line, window, cx);
                    })
                    .into_any_element()
            } else if let (Some(href), Some(open_url)) =
                (model.href.clone(), actions.open_url.clone())
            {
                link_body()
                    .id(SharedString::from(format!("tool-url-link-{href}")))
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        open_url(href.clone(), window, cx);
                    })
                    .into_any_element()
            } else {
                link_body().into_any_element()
            };
            header = header.child(link);
        } else if model.file_targets.is_some()
            && model.state == ToolRowState::Ok
            && actions.open_file.is_some()
            && exit_label.is_none()
        {
            let mut links = div()
                .flex_none()
                .min_w_0()
                .truncate()
                .text_size(px(13.0))
                .line_height(px(24.0));
            for (index, target) in model
                .file_targets
                .clone()
                .unwrap_or_default()
                .iter()
                .enumerate()
            {
                if index > 0 {
                    links = links.child(SharedString::from(FILE_TARGET_SEPARATOR));
                }
                if let Some(from) = &target.from {
                    links = links.child(SharedString::from(format!("{from}{FILE_TARGET_MOVE}")));
                }
                if let (Some(path), Some(open_file)) =
                    (target.file_path.clone(), actions.open_file.clone())
                {
                    let label = target.label.clone();
                    links = links.child(
                        div()
                            .id(SharedString::from(format!("tool-target-{path}")))
                            .underline()
                            .cursor_pointer()
                            .child(SharedString::from(label))
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                open_file(path.clone(), None, window, cx);
                            }),
                    );
                } else {
                    links = links.child(SharedString::from(target.label.clone()));
                }
            }
            header = header.child(links);
        } else {
            header = header.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.0))
                    .line_height(px(24.0))
                    .text_color(row_color)
                    .child(SharedString::from(summary_text.clone())),
            );
        }
        if let Some(exit_label) = &exit_label {
            header = header.child(exit_code_badge(exit_label, cx));
        }
        if let Some(suffix) = suffix.filter(|suffix| !suffix.is_empty()) {
            header = header.child(
                div()
                    .flex_none()
                    .ml(px(4.0))
                    .text_size(px(13.0))
                    .line_height(px(24.0))
                    .child(SharedString::from(suffix)),
            );
        }
        if let Some((added, removed)) = totals {
            header = header.child(
                div()
                    .flex_none()
                    .ml(px(10.0))
                    .font_family("monospace")
                    .text_size(px(11.0))
                    .child(
                        div()
                            .text_color(if open {
                                p.alias_state_success_primary
                            } else {
                                row_color
                            })
                            .child(SharedString::from(format!("+{added}"))),
                    )
                    .child(SharedString::from(" "))
                    .child(
                        div()
                            .text_color(if open {
                                p.alias_state_error_primary
                            } else {
                                row_color
                            })
                            .child(SharedString::from(format!("-{removed}"))),
                    ),
            );
        }
    }

    let header: Div = header;
    let mut root = div().flex().flex_col();
    if expandable {
        let toggle = actions.toggle.clone();
        let key_toggle = actions.toggle.clone();
        let stateful = header
            .id(SharedString::from(format!(
                "tool-row-{}-{}",
                model
                    .tool_name
                    .clone()
                    .unwrap_or_else(|| model.variant.as_str().to_string()),
                model.title
            )))
            .focusable()
            .tab_index(0)
            .focus_ring(cx)
            .cursor_pointer()
            .on_click(move |_, window, cx| {
                if let Some(toggle) = &toggle {
                    toggle(window, cx);
                }
            })
            .on_key_down(move |event, window, cx| {
                if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    if let Some(toggle) = &key_toggle {
                        toggle(window, cx);
                    }
                }
            });
        root = root.child(stateful);
    } else {
        root = root.child(header);
    }

    if open {
        let mut body = div().flex().flex_col();
        if let Some(ask) = &model.ask_question {
            body = body.child(ask_question_card(ask, cx));
        } else if let Some(terminal) = &model.terminal {
            body = body.child(terminal_card(terminal, t, cx));
        } else if let Some(diff) = &model.diff {
            body = body.child(diff_card(diff, cx));
            if model.state == ToolRowState::Error {
                if let Some(output) = &model.output {
                    body = body.child(io_card(None, Some(output), true, t, cx));
                }
            }
        } else if let Some(read) = &model.read {
            body = body.child(read_card(read, cx));
        } else if let Some(image) = &model.image {
            body = body.child(image_card(image, t, cx));
        } else if let Some(search) = &model.search {
            body = body.child(search_card(search, t, cx));
        } else if let Some(web) = &model.web {
            body = body.child(web_card(web, t, cx));
        } else if let Some(details) = &model.details {
            body = body.child(tool_details(details, cx));
        } else {
            let formatted = model
                .body_raw
                .as_deref()
                .and_then(|raw| format_tool_body(model.variant, raw));
            let code_input = formatted
                .as_deref()
                .filter(|_| model.variant != ToolRowVariant::Code);
            if model.variant == ToolRowVariant::Code {
                if let Some(code) = &formatted {
                    body = body.child(
                        div()
                            .max_h(px(260.0))
                            .overflow_hidden()
                            .child(render_code_surface(code, Some("typescript"), cx)),
                    );
                }
            }
            if code_input.is_some() || model.output.is_some() {
                body = body.child(io_card(
                    code_input,
                    model.output.as_deref(),
                    model.state == ToolRowState::Error,
                    t,
                    cx,
                ));
            }
        }
        if let Some(inspect) = actions.inspect.clone() {
            body = body.child(
                div()
                    .id("tool-row-inspect")
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .mt(px(4.0))
                    .mb(px(2.0))
                    .ml(px(4.0))
                    .px(px(8.0))
                    .py(px(2.0))
                    .border(px(0.5))
                    .border_color(p.alias_border_l3)
                    .rounded(px(radius::PILL))
                    .bg(p.alias_bg_base)
                    .cursor_pointer()
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .text_color(p.alias_label_secondary)
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        inspect(window, cx);
                    })
                    .child(
                        icon("inspect-outline")
                            .size(12.0)
                            .color(p.alias_label_secondary),
                    )
                    .child(SharedString::from(tr(t, "row.inspect"))),
            );
        }
        root = root.child(body);
    }
    root.into_any_element()
}

/// Render the specialized Bash sample row state in the same geometry.
pub fn bash_row(
    model: &ToolRowRenderModel,
    actions: &ToolRowActions,
    t: &TranslateFn<'_>,
    cx: &App,
) -> AnyElement {
    tool_row(model, actions, t, cx)
}
