//! Process-group titles and completed-Turn process footer.

use crate::units::u115a::format::format_run_duration;
use crate::units::u115a::locale::{t, t_with};
use crate::units::u115a::model::{
    ProcessActivity, ProcessActivityCount, TurnEndReason, TurnProcessChatData, TurnStatus,
};
use crate::units::u126a::commands::UiAction;
use dsh_ui_prelude::gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, div, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale, icon};

fn first_lower(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn activity_label(kind: ProcessActivity, locale: Locale) -> String {
    let key = match kind {
        ProcessActivity::Read => "message.stepProcess.done.read",
        ProcessActivity::ReadImage => "message.stepProcess.done.readImage",
        ProcessActivity::Search => "message.stepProcess.done.search",
        ProcessActivity::Write => "message.stepProcess.done.write",
        ProcessActivity::Edit => "message.stepProcess.done.edit",
        ProcessActivity::Commands => "message.stepProcess.done.commands",
        ProcessActivity::Code => "message.stepProcess.done.code",
        ProcessActivity::WebSearch => "message.stepProcess.done.webSearch",
        ProcessActivity::WebFetch => "message.stepProcess.done.webFetch",
        ProcessActivity::Subagents => "message.stepProcess.done.subagents",
        ProcessActivity::Plan => "message.stepProcess.done.plan",
        ProcessActivity::Questions => "message.stepProcess.done.questions",
        ProcessActivity::Tools => "message.stepProcess.done.tools",
        ProcessActivity::Context => "message.stepProcess.done.context",
    };
    t(locale, key)
}

/// Exact folded step-process title: top three categories, lowercase continuation,
/// shared prefix elision for two, comma joins for three, and an ellipsis category
/// when more categories exist.
pub fn process_title(counts: &[ProcessActivityCount], locale: Locale) -> String {
    let labels: Vec<String> = counts
        .iter()
        .take(3)
        .map(|count| activity_label(count.kind, locale))
        .collect();
    let Some(first) = labels.first().cloned() else {
        return t(locale, "message.stepProcess.done.thinking");
    };
    let continuation = |label: &str| first_lower(label);
    let Some(second) = labels.get(1).cloned() else {
        return first;
    };
    if labels.len() == 2 {
        let prefix = t(locale, "message.stepProcess.sharedPrefix");
        let shared =
            !prefix.is_empty() && first.starts_with(&prefix) && second.starts_with(&prefix);
        let second = continuation(if shared {
            &second[prefix.len()..]
        } else {
            &second
        });
        return t_with(
            locale,
            "message.stepProcess.joinTwo",
            &[("first", first), ("second", second)],
        );
    }
    let title = std::iter::once(first)
        .chain(labels.iter().skip(1).map(|label| continuation(label)))
        .collect::<Vec<_>>()
        .join(&t(locale, "message.stepProcess.comma"));
    if counts.len() > 3 {
        t_with(locale, "message.stepProcess.more", &[("title", title)])
    } else {
        title
    }
}

pub struct TurnProcessPresentation<'a> {
    pub data: &'a TurnProcessChatData,
    pub turn_status: Option<TurnStatus>,
    pub end_reason: Option<TurnEndReason>,
    pub start_time_ms: Option<i64>,
    pub end_time_ms: Option<i64>,
    pub foldable: bool,
    pub has_content: bool,
    pub always_open: bool,
}

/// Footer visibility, collapse affordance, stopped/failed/worked label and exact
/// one-second-minimum duration rule.
pub fn turn_process_footer_text(
    input: &TurnProcessPresentation<'_>,
    locale: Locale,
) -> Option<(String, bool)> {
    if input.turn_status != Some(TurnStatus::Closed) {
        return None;
    }
    let stopped = matches!(
        input.end_reason,
        Some(TurnEndReason::Aborted | TurnEndReason::Interrupted)
    );
    let elapsed = match (input.start_time_ms, input.end_time_ms) {
        (Some(start), Some(end)) => Some((end - start).max(1000)),
        _ => None,
    };
    let duration = match (elapsed, stopped, input.end_reason) {
        (Some(ms), false, reason) if reason != Some(TurnEndReason::Error) => Some(
            format_run_duration(ms, locale)
                .into_iter()
                .map(|part| part.text)
                .collect::<String>(),
        ),
        _ => None,
    };
    let label = if stopped {
        t(locale, "message.stopped")
    } else if input.end_reason == Some(TurnEndReason::Error) {
        t(locale, "message.turnProcess.failed")
    } else if let Some(duration) = duration {
        format!("{}{duration}", t(locale, "message.turnProcess.took"))
    } else {
        t(locale, "message.turnProcess.worked")
    };
    let can_collapse = input.foldable && input.has_content && !input.always_open;
    Some((label, can_collapse))
}

fn count_part(key: &'static str, count: u32, locale: Locale) -> String {
    let key = if count == 1 {
        format!("{key}.one")
    } else {
        format!("{key}.other")
    };
    t_with(locale, &key, &[("count", count.to_string())])
}

/// Aggregate facts appended to the process disclosure.
pub fn turn_process_stats(data: &TurnProcessChatData, locale: Locale) -> Vec<String> {
    let mut parts = Vec::new();
    if data.message_count > 0 {
        parts.push(count_part(
            "message.turnProcess.messages",
            data.message_count,
            locale,
        ));
    }
    if data.tool_call_count > 0 {
        parts.push(count_part(
            "message.turnProcess.toolCalls",
            data.tool_call_count,
            locale,
        ));
    }
    if data.subagent_count > 0 {
        parts.push(count_part(
            "message.turnProcess.subagents",
            data.subagent_count,
            locale,
        ));
    }
    parts
}

/// Native completed-Turn footer. The disclosure body is supplied by the parent
/// process projection; this row owns exact chrome, duration copy and generation-aware
/// affordance only.
pub fn render_turn_process_footer(
    input: &TurnProcessPresentation<'_>,
    open: bool,
    on_toggle: Option<UiAction>,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let Some((label, can_collapse)) = turn_process_footer_text(input, locale) else {
        return div().into_any_element();
    };
    let p = cx.theme().palette;
    let row_body = || {
        div()
            .flex()
            .flex_row()
            .items_center()
            .h(px(33.0))
            .gap(px(6.0))
            .text_size(px(13.0))
            .line_height(px(20.0))
            .text_color(p.alias_label_tertiary)
            .child(
                icon(if open {
                    "chevron-down-outline"
                } else {
                    "chevron-right-outline"
                })
                .size(14.0),
            )
            .child(label)
    };
    let row: AnyElement = if can_collapse {
        if let Some(action) = on_toggle {
            row_body()
                .id("turn-process-footer")
                .cursor_pointer()
                .focusable()
                .tab_index(0)
                .on_click(move |_, window, cx| action(window, cx))
                .into_any_element()
        } else {
            row_body().into_any_element()
        }
    } else {
        row_body().into_any_element()
    };
    div()
        .pb(px(8.0))
        .border_b(px(0.5))
        .border_color(p.alias_border_l1)
        .child(row)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(kind: ProcessActivity, count: u32) -> ProcessActivityCount {
        ProcessActivityCount { kind, count }
    }

    #[test]
    fn process_title_ranks_three_and_falls_back_to_thinking() {
        assert_eq!(process_title(&[], Locale::En), "Analysis completed");
        let title = process_title(
            &[
                count(ProcessActivity::Read, 1),
                count(ProcessActivity::Search, 5),
                count(ProcessActivity::Commands, 2),
                count(ProcessActivity::Tools, 1),
            ],
            Locale::En,
        );
        assert!(title.ends_with(", etc."));
        assert!(title.contains("searched"));
    }
}
