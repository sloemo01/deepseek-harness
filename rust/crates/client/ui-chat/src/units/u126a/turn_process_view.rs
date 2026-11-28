//! Process-group titles and completed-Turn process footer.

use crate::units::u115a::format::{RunDurationPart, format_run_duration};
use crate::units::u115a::locale::{t, t_with};
use crate::units::u115a::model::{
    ProcessActivity, ProcessActivityCount, TurnEndReason, TurnProcessChatData, TurnStatus,
};
use crate::units::u116c::framework::SessionEventLike;
use crate::units::u126a::commands::UiAction;
use dsh_ui_prelude::gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, div, px,
};
use dsh_ui_prelude::{ActiveTheme, FluentBuilder, Locale, icon};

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

/// Localized footer copy plus duration fragments that need numeric styling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnProcessFooterContent {
    /// Static label, or the localized prefix immediately before duration fragments.
    pub label: String,
    /// Exact elapsed-time fragments; empty for stopped, failed, and missing-time rows.
    pub duration_parts: Vec<RunDurationPart>,
    pub can_collapse: bool,
}

impl TurnProcessFooterContent {
    /// Plain accessible/text form of the footer label.
    pub fn text(&self) -> String {
        let duration = self
            .duration_parts
            .iter()
            .map(|part| part.text.as_str())
            .collect::<String>();
        format!("{}{duration}", self.label)
    }
}

fn closed_turn_footer_content(
    turn_status: Option<TurnStatus>,
    end_reason: Option<TurnEndReason>,
    start_time_ms: Option<i64>,
    end_time_ms: Option<i64>,
    can_collapse: bool,
    locale: Locale,
) -> Option<TurnProcessFooterContent> {
    if turn_status != Some(TurnStatus::Closed) {
        return None;
    }
    let stopped = matches!(
        end_reason,
        Some(TurnEndReason::Aborted | TurnEndReason::Interrupted)
    );
    let elapsed = match (start_time_ms, end_time_ms) {
        (Some(start), Some(end)) => Some((end - start).max(1000)),
        _ => None,
    };
    let duration_parts = match (elapsed, stopped, end_reason) {
        (Some(ms), false, reason) if reason != Some(TurnEndReason::Error) => {
            format_run_duration(ms, locale)
        }
        _ => Vec::new(),
    };
    let label = if stopped {
        t(locale, "message.stopped")
    } else if end_reason == Some(TurnEndReason::Error) {
        t(locale, "message.turnProcess.failed")
    } else if duration_parts.is_empty() {
        t(locale, "message.turnProcess.worked")
    } else {
        t(locale, "message.turnProcess.took")
    };
    Some(TurnProcessFooterContent {
        label,
        duration_parts,
        can_collapse,
    })
}

/// Footer visibility, collapse affordance, stopped/failed/worked label and exact
/// one-second-minimum duration rule.
pub fn turn_process_footer_content(
    input: &TurnProcessPresentation<'_>,
    locale: Locale,
) -> Option<TurnProcessFooterContent> {
    closed_turn_footer_content(
        input.turn_status,
        input.end_reason,
        input.start_time_ms,
        input.end_time_ms,
        input.foldable && input.has_content && !input.always_open,
        locale,
    )
}

/// Compatibility plain-text form of [`turn_process_footer_content`].
pub fn turn_process_footer_text(
    input: &TurnProcessPresentation<'_>,
    locale: Locale,
) -> Option<(String, bool)> {
    let content = turn_process_footer_content(input, locale)?;
    Some((content.text(), content.can_collapse))
}

fn raw_turn_end_reason(event: &SessionEventLike) -> Option<TurnEndReason> {
    match event
        .data
        .get("reason")
        .and_then(|reason| reason.get("kind"))
        .and_then(serde_json::Value::as_str)
    {
        Some("aborted") => Some(TurnEndReason::Aborted),
        Some("interrupted") => Some(TurnEndReason::Interrupted),
        Some("error") => Some(TurnEndReason::Error),
        Some("max-tokens" | "maxTokens") => Some(TurnEndReason::MaxTokens),
        Some("completed") => Some(TurnEndReason::Completed),
        _ => None,
    }
}

/// Bridge raw durable session events into the terminal Turn status rows shown
/// by the flat native transcript. Only a turn with both its real start and end
/// publishes a row; omitted starts withhold elapsed time rather than inferring
/// it from later loaded content. Evidence is scalar per turn rather than a clone
/// of the source event payloads.
pub fn transcript_turn_status_rows(
    events: &[SessionEventLike],
    locale: Locale,
) -> Vec<crate::units::u115a::transcript::Row> {
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct TurnEvidence {
        start_time_ms: Option<u64>,
        end: Option<TurnEndEvidence>,
    }

    struct TurnEndEvidence {
        seq: u64,
        time_ms: u64,
        reason: Option<TurnEndReason>,
    }

    let mut order = Vec::new();
    let mut turns: BTreeMap<u64, TurnEvidence> = BTreeMap::new();
    for event in events {
        let Some(turn) = event.data_u64("turn") else {
            continue;
        };
        let evidence = turns.entry(turn).or_insert_with(|| {
            order.push(turn);
            TurnEvidence::default()
        });
        match event.event_type.as_str() {
            "turn/start" if evidence.start_time_ms.is_none() => {
                evidence.start_time_ms = Some(event.time);
            }
            "turn/end" if evidence.end.is_none() => {
                evidence.end = Some(TurnEndEvidence {
                    seq: event.seq,
                    time_ms: event.time,
                    reason: raw_turn_end_reason(event),
                });
            }
            _ => {}
        }
    }

    let mut rows = Vec::new();
    for turn in order {
        let Some(evidence) = turns.get(&turn) else {
            continue;
        };
        let Some(end) = &evidence.end else {
            continue;
        };
        let start_time_ms = evidence
            .start_time_ms
            .and_then(|time| i64::try_from(time).ok());
        let end_time_ms = i64::try_from(end.time_ms).ok();
        let content = closed_turn_footer_content(
            Some(TurnStatus::Closed),
            end.reason,
            start_time_ms,
            end_time_ms,
            false,
            locale,
        );
        let Some(content) = content else {
            continue;
        };
        rows.push(crate::units::u115a::transcript::Row::TurnStatus {
            seq: end.seq,
            label: content.label,
            duration: content.duration_parts,
        });
    }
    rows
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
    let Some(content) = turn_process_footer_content(input, locale) else {
        return div().into_any_element();
    };
    let p = cx.theme().palette;
    let mut duration_font = dsh_ui_prelude::gpui::font(cx.theme().typography.code_family.clone());
    duration_font.features =
        dsh_ui_prelude::gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]));
    let mut label = div()
        .flex()
        .flex_row()
        .items_center()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(content.label);
    for part in content.duration_parts {
        let part_text = part.text;
        label = label.child(
            div()
                .when(part.numeric, |d| d.font(duration_font.clone()))
                .child(part_text),
        );
    }
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .h_full()
        .gap(px(6.0))
        .text_size(px(14.0))
        .line_height(px(24.0))
        .text_color(p.alias_label_tertiary)
        .child(label);
    if content.can_collapse {
        row = row.child(
            icon(if open {
                "chevron-down-outline"
            } else {
                "chevron-right-outline"
            })
            .size(14.0),
        );
    }
    let row: AnyElement = if content.can_collapse {
        if let Some(action) = on_toggle {
            row.id("turn-process-footer")
                .cursor_pointer()
                .focusable()
                .tab_index(0)
                .on_click(move |_, window, cx| action(window, cx))
                .into_any_element()
        } else {
            row.into_any_element()
        }
    } else {
        row.into_any_element()
    };
    div()
        .w_full()
        .h(px(33.0))
        .pb(px(8.0))
        .border_b(px(0.5))
        .border_color(p.alias_border_l2)
        .child(row)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(kind: ProcessActivity, count: u32) -> ProcessActivityCount {
        ProcessActivityCount { kind, count }
    }

    static PROCESS_DATA: TurnProcessChatData = TurnProcessChatData {
        turn: 1,
        control_anchor_seq: 10,
        process_start_seq: 10,
        answer_anchor_seq: Some(20),
        answer_step: Some(1),
        inline_reasoning: true,
        message_count: 1,
        tool_call_count: 1,
        subagent_count: 0,
        turn_status: Some(TurnStatus::Closed),
        end_reason: None,
        start_time_ms: None,
        end_time_ms: None,
    };

    fn presentation(
        end_reason: Option<TurnEndReason>,
        start_time_ms: Option<i64>,
        end_time_ms: Option<i64>,
    ) -> TurnProcessPresentation<'static> {
        TurnProcessPresentation {
            data: &PROCESS_DATA,
            turn_status: Some(TurnStatus::Closed),
            end_reason,
            start_time_ms,
            end_time_ms,
            foldable: true,
            has_content: true,
            always_open: false,
        }
    }

    #[test]
    fn footer_renders_exact_completed_elapsed_time() {
        let input = presentation(Some(TurnEndReason::Completed), Some(1_000), Some(49_000));
        let content = turn_process_footer_content(&input, Locale::En).expect("closed footer");
        assert_eq!(content.text(), "Completed in 48s");
        assert_eq!(
            content
                .duration_parts
                .iter()
                .map(|part| (part.text.as_str(), part.numeric))
                .collect::<Vec<_>>(),
            vec![("48", true), ("s", false)]
        );
        assert!(content.can_collapse);
    }

    #[test]
    fn footer_replaces_elapsed_time_for_stopped_turns() {
        for reason in [TurnEndReason::Aborted, TurnEndReason::Interrupted] {
            let input = presentation(Some(reason), Some(1_000), Some(49_000));
            let content = turn_process_footer_content(&input, Locale::En).expect("closed footer");
            assert_eq!(content.text(), "Stopped");
            assert!(content.duration_parts.is_empty());
        }
    }

    #[test]
    fn footer_replaces_elapsed_time_for_failed_turns() {
        let input = presentation(Some(TurnEndReason::Error), Some(1_000), Some(49_000));
        let content = turn_process_footer_content(&input, Locale::En).expect("closed footer");
        assert_eq!(content.text(), "Failed");
        assert!(content.duration_parts.is_empty());
    }

    #[test]
    fn other_end_reasons_retain_elapsed_time() {
        let input = presentation(Some(TurnEndReason::MaxTokens), Some(1_000), Some(49_000));
        let content = turn_process_footer_content(&input, Locale::En).expect("closed footer");
        assert_eq!(content.text(), "Completed in 48s");
    }

    #[test]
    fn footer_is_hidden_until_the_turn_closes() {
        let mut input = presentation(Some(TurnEndReason::Completed), Some(1_000), Some(49_000));
        input.turn_status = Some(TurnStatus::Open);
        assert_eq!(turn_process_footer_content(&input, Locale::En), None);
    }

    #[test]
    fn missing_start_uses_completed_without_elapsed_time() {
        let input = presentation(Some(TurnEndReason::Completed), None, Some(49_000));
        let (label, _) = turn_process_footer_text(&input, Locale::En).expect("closed turn");
        assert_eq!(label, "Completed");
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

    #[test]
    fn raw_turn_events_project_completed_status_row() {
        let rows = transcript_turn_status_rows(
            &[
                SessionEventLike::new("turn/start", 1, 1_000, serde_json::json!({"turn": 1})),
                SessionEventLike::new(
                    "turn/end",
                    2,
                    49_000,
                    serde_json::json!({"turn": 1, "reason": {"kind": "completed"}}),
                ),
            ],
            Locale::En,
        );
        let [
            crate::units::u115a::transcript::Row::TurnStatus {
                label, duration, ..
            },
        ] = rows.as_slice()
        else {
            panic!("expected one turn-status row");
        };
        assert_eq!(label.as_str(), "Completed in ");
        assert_eq!(
            duration
                .iter()
                .map(|part| part.text.as_str())
                .collect::<String>(),
            "48s"
        );
    }

    #[test]
    fn raw_turn_events_project_replacement_statuses() {
        for (kind, expected) in [
            ("aborted", "Stopped"),
            ("interrupted", "Stopped"),
            ("error", "Failed"),
        ] {
            let rows = transcript_turn_status_rows(
                &[
                    SessionEventLike::new("turn/start", 1, 1_000, serde_json::json!({"turn": 1})),
                    SessionEventLike::new(
                        "turn/end",
                        2,
                        49_000,
                        serde_json::json!({"turn": 1, "reason": {"kind": kind}}),
                    ),
                ],
                Locale::En,
            );
            let [
                crate::units::u115a::transcript::Row::TurnStatus {
                    label, duration, ..
                },
            ] = rows.as_slice()
            else {
                panic!("expected one turn-status row");
            };
            assert_eq!(label.as_str(), expected);
            assert!(duration.is_empty());
        }
    }
}
