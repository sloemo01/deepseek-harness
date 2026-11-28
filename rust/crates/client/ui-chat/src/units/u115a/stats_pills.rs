//! Composer session-statistics pills: whole-log selectors, compact/detailed
//! readings, and native trigger-anchored dialogs.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use dsh_client_ui_conversation::units::u117a::records::{
    ConversationNode, ToolPhase as ConversationToolPhase,
};
use dsh_llm_token_meter::units::u090b::{TokenUsageProjection, TokenUsageProjectionDefinition};
use dsh_session_session_stats::units::u028c::{
    SESSION_STATS_PROJECTION_KEY, SessionStatsProjection,
};
use dsh_ui_prelude::gpui::{
    AnyElement, App, AppContext, Context, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, deferred, div,
    px, relative,
};
use dsh_ui_prelude::{ActiveTheme, FluentBuilder, FocusRing, Locale, icon};
use serde_json::Value;

use crate::units::u115a::format::{
    format_cache_hit_percent, format_exact_tokens, format_tokens, format_tokens_per_second,
};
use crate::units::u115a::locale::{t, t_with};
use crate::units::u115a::model::{ChatNode, ChatNodeData, ToolCallBlock, assistant_step_reading};
use crate::units::u115a::settings::PerformanceUsageMode;

/// Pure derivation used by composer statistics pills. Field names mirror the
/// durable `sessionStats` projection so projection and fallback swap wholesale.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WindowStats {
    pub turns: u64,
    pub steps: u64,
    pub llm_ms: u64,
    pub tool_ms: u64,
    pub ttft_ms: u64,
    pub ttft_steps: u64,
    pub decode_ms: u64,
    pub decode_tokens: u64,
}

impl From<SessionStatsProjection> for WindowStats {
    fn from(value: SessionStatsProjection) -> Self {
        Self {
            turns: value.turns,
            steps: value.steps,
            llm_ms: value.llm_ms,
            tool_ms: value.tool_ms,
            ttft_ms: value.ttft_ms,
            ttft_steps: value.ttft_steps,
            decode_ms: value.decode_ms,
            decode_tokens: value.decode_tokens,
        }
    }
}

fn usage_output_tokens(usage: Option<&Value>) -> Option<u64> {
    let value = usage?.get("outputTokens")?.as_f64()?;
    (value.is_finite() && value >= 0.0).then_some(value as u64)
}

/// Fold assistant and tool-result nodes into window-scoped display totals.
/// This is only the fallback for assemblies without the durable projection.
pub fn derive_stats<'a>(nodes: impl IntoIterator<Item = &'a ChatNode>) -> WindowStats {
    let mut turns = BTreeSet::new();
    let mut stats = WindowStats::default();
    for node in nodes {
        match &node.data {
            ChatNodeData::ToolCall(tool) => {
                if let ToolCallBlock::Result(result) = &tool.root
                    && let Some(call_time) = result.call_time
                {
                    stats.tool_ms += result.time.saturating_sub(call_time);
                }
            }
            ChatNodeData::AssistantStep(step) => {
                let Some(final_node) = &step.final_node else {
                    continue;
                };
                turns.insert(final_node.turn);
                stats.steps += 1;
                if let Some(timing) = final_node.timing
                    && let Some(start) = timing.step_start_time
                {
                    stats.llm_ms += timing.completed_time.saturating_sub(start);
                }
                let reading = assistant_step_reading(final_node);
                if let Some(ttft) = reading.ttft_ms {
                    stats.ttft_ms += ttft;
                    stats.ttft_steps += 1;
                }
                if let (Some(decode_ms), Some(output_tokens)) =
                    (reading.decode_ms, reading.output_tokens)
                {
                    stats.decode_ms += decode_ms;
                    stats.decode_tokens += output_tokens;
                }
            }
            _ => {}
        }
    }
    stats.turns = turns.len() as u64;
    stats
}

/// Equivalent fallback over the native conversation assembler's node window.
/// The production shell renders that window; Chat-target tests exercise the
/// typed Chat-node fold above. Both carry the same timing/token semantics.
pub fn derive_stats_from_conversation_nodes(nodes: &[ConversationNode]) -> WindowStats {
    let mut turns = BTreeSet::new();
    let mut stats = WindowStats::default();
    for node in nodes {
        match node {
            ConversationNode::Assistant {
                turn,
                usage,
                timing,
                ..
            } => {
                turns.insert(*turn);
                stats.steps += 1;
                if let Some(timing) = timing {
                    if let Some(start) = timing.step_start_time {
                        stats.llm_ms += (timing.completed_time - start).max(0) as u64;
                    }
                    if let Some(first) = timing.first_token_time {
                        if let Some(start) = timing.step_start_time {
                            stats.ttft_ms += (first - start).max(0) as u64;
                            stats.ttft_steps += 1;
                        }
                        if let Some(output_tokens) = usage_output_tokens(usage.as_ref()) {
                            stats.decode_ms += (timing.completed_time - first).max(0) as u64;
                            stats.decode_tokens += output_tokens;
                        }
                    }
                }
            }
            ConversationNode::Tool { block, .. } => {
                if let ConversationToolPhase::Settled(result) = &block.phase {
                    stats.tool_ms += (result.time - block.time).max(0) as u64;
                }
            }
            _ => {}
        }
    }
    stats.turns = turns.len() as u64;
    stats
}

/// Equivalent fallback over the browser transcript row window the production
/// GPUI shell renders. Rows carry the same durable timing/usage facts as the
/// conversation-node window, so the displayed figures agree with the typed
/// folds above wherever both see the same events.
pub fn derive_stats_from_browser_rows(
    rows: &[crate::browser::BrowserTranscriptRow],
) -> WindowStats {
    use crate::browser::BrowserTranscriptRow;

    fn tool_wall_ms(call: &crate::browser::BrowserToolCall) -> u64 {
        let mut total = 0u64;
        if let Some(result_time) = call.result_time {
            total += (result_time - call.time).max(0.0) as u64;
        }
        for child in &call.sub_calls {
            total += tool_wall_ms(child);
        }
        total
    }

    let mut turns = BTreeSet::new();
    let mut stats = WindowStats::default();
    for row in rows {
        match row {
            BrowserTranscriptRow::Assistant(assistant) => {
                // The oracle fold counts only settled steps (finalNode present);
                // a streaming row has no completed timing/token evidence yet.
                if assistant.status == "running" {
                    continue;
                }
                turns.insert(assistant.turn);
                stats.steps += 1;
                if let Some(timing) = assistant.timing {
                    if let Some(start) = timing.step_start_time {
                        stats.llm_ms += (timing.completed_time - start).max(0.0) as u64;
                    }
                    if let Some(first) = timing.first_token_time {
                        if let Some(start) = timing.step_start_time {
                            stats.ttft_ms += (first - start).max(0.0) as u64;
                            stats.ttft_steps += 1;
                        }
                        if let Some(output_tokens) = usage_output_tokens(assistant.usage.as_ref()) {
                            stats.decode_ms += (timing.completed_time - first).max(0.0) as u64;
                            stats.decode_tokens += output_tokens;
                        }
                    }
                }
            }
            BrowserTranscriptRow::Tool(tool) => {
                stats.tool_ms += tool_wall_ms(&tool.call);
            }
            BrowserTranscriptRow::Surface(_)
            | BrowserTranscriptRow::TurnProcess(_)
            | BrowserTranscriptRow::RunningStatus(_) => {}
        }
    }
    stats.turns = turns.len() as u64;
    stats
}

/// Decode the canonical whole-log `sessionStats` wire value.
pub fn decode_session_stats(value: &Value) -> Option<SessionStatsProjection> {
    serde_json::from_value(value.clone()).ok()
}

/// Decode the canonical cumulative `tokenUsage` wire value.
pub fn decode_token_usage(value: &Value) -> Option<TokenUsageProjection> {
    serde_json::from_value(value.clone()).ok()
}

/// Select `sessionStats` from a projection-value frame.
pub fn select_session_stats(values: &BTreeMap<String, Value>) -> Option<SessionStatsProjection> {
    values
        .get(SESSION_STATS_PROJECTION_KEY)
        .and_then(decode_session_stats)
}

/// Select `tokenUsage` from a projection-value frame.
pub fn select_token_usage(values: &BTreeMap<String, Value>) -> Option<TokenUsageProjection> {
    values
        .get(TokenUsageProjectionDefinition::KEY)
        .and_then(decode_token_usage)
}

/// Sum the three disjoint prompt-side billing buckets.
pub fn billed_input_tokens(usage: &TokenUsageProjection) -> u64 {
    usage
        .uncached_input_tokens
        .saturating_add(usage.cache_read_tokens)
        .saturating_add(usage.cache_write_tokens)
}

/// Display-ready cache-hit share of prompt-side input over the durable log.
pub fn cache_hit_percent(usage: &TokenUsageProjection) -> Option<String> {
    format_cache_hit_percent(usage.cache_read_tokens, billed_input_tokens(usage), 0)
}

/// Compact duration: 45.2s under a minute, 2m42s from there on.
pub fn format_compact_duration(ms: u64, locale: Locale) -> String {
    let seconds = ms as f64 / 1000.0;
    if seconds < 60.0 {
        let rounded = (seconds * 10.0).round() / 10.0;
        let text = if rounded.fract() == 0.0 {
            format!("{}", rounded as u64)
        } else {
            format!("{rounded:.1}")
        };
        t_with(locale, "duration.compactSeconds", &[("seconds", text)])
    } else {
        let whole = seconds.round() as u64;
        t_with(
            locale,
            "duration.compactMinutes",
            &[
                ("minutes", (whole / 60).to_string()),
                ("seconds", (whole % 60).to_string()),
            ],
        )
    }
}

pub fn decode_speed(stats: WindowStats, locale: Locale) -> Option<String> {
    if stats.decode_ms == 0 {
        return None;
    }
    let tps = stats.decode_tokens as f64 / (stats.decode_ms as f64 / 1000.0);
    Some(t_with(
        locale,
        "message.tokensPerSecond",
        &[("tps", format_tokens_per_second(tps))],
    ))
}

fn exact_count(value: u64, locale: Locale) -> String {
    t_with(
        locale,
        "message.turnUsage.count",
        &[("count", format_exact_tokens(value, locale))],
    )
}

/// Dock entry id carried by each pill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatId {
    Activity,
    Usage,
}

impl StatId {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Activity => "activity",
            Self::Usage => "usage",
        }
    }

    const fn icon(self) -> &'static str {
        match self {
            Self::Activity => "gauge-outline",
            Self::Usage => "database-outline",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatDialogRow {
    pub label: String,
    pub value: String,
}

/// Display derivation for one pill. `interactive` is the oracle's button /
/// dialog distinction: static compact readings never invite a click.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatPillModel {
    pub stat: StatId,
    pub segments: Vec<String>,
    pub text: String,
    pub interactive: bool,
    pub title: String,
    pub title_value: Option<String>,
    pub rows: Vec<StatDialogRow>,
}

fn pill_model(
    stat: StatId,
    first: String,
    second: Option<String>,
    interactive: bool,
    title: String,
    title_value: Option<String>,
    rows: Vec<StatDialogRow>,
) -> StatPillModel {
    let mut segments = vec![first];
    if let Some(second) = second {
        segments.push(second);
    }
    StatPillModel {
        stat,
        text: segments.join(" · "),
        segments,
        interactive,
        title,
        title_value,
        rows,
    }
}

/// Turn/step counts with whole-session speed. Compact keeps only the speed.
pub fn activity_pill_model(
    stats: WindowStats,
    mode: PerformanceUsageMode,
    locale: Locale,
) -> Option<StatPillModel> {
    let speed = decode_speed(stats, locale);
    if mode == PerformanceUsageMode::Compact {
        return speed.map(|speed| {
            pill_model(
                StatId::Activity,
                speed,
                None,
                false,
                String::new(),
                None,
                Vec::new(),
            )
        });
    }
    if stats.steps == 0 {
        return None;
    }
    let counts = t_with(
        locale,
        "stats.counts",
        &[
            ("turns", stats.turns.to_string()),
            ("steps", stats.steps.to_string()),
        ],
    );
    let mut rows = Vec::new();
    if stats.llm_ms > 0 {
        rows.push(StatDialogRow {
            label: t(locale, "stats.dialog.llmTime"),
            value: format_compact_duration(stats.llm_ms, locale),
        });
    }
    if stats.tool_ms > 0 {
        rows.push(StatDialogRow {
            label: t(locale, "stats.dialog.toolTime"),
            value: format_compact_duration(stats.tool_ms, locale),
        });
    }
    if stats.ttft_steps > 0 {
        rows.push(StatDialogRow {
            label: t(locale, "stats.dialog.ttft"),
            value: format_compact_duration(stats.ttft_ms / stats.ttft_steps, locale),
        });
    }
    if let Some(speed) = &speed {
        rows.push(StatDialogRow {
            label: t(locale, "stats.dialog.speed"),
            value: speed.clone(),
        });
    }
    let interactive = !rows.is_empty();
    Some(pill_model(
        StatId::Activity,
        counts.clone(),
        speed,
        interactive,
        t(locale, "stats.dialog.title"),
        interactive.then_some(counts),
        rows,
    ))
}

/// Whole-log token total and cache hit. Compact keeps only cache hit.
pub fn usage_pill_model(
    usage: Option<&TokenUsageProjection>,
    mode: PerformanceUsageMode,
    locale: Locale,
) -> Option<StatPillModel> {
    let usage = usage?;
    if billed_input_tokens(usage) == 0 && usage.output_tokens == 0 {
        return None;
    }
    let cache_hit = cache_hit_percent(usage);
    let cache_hit_text = cache_hit
        .as_ref()
        .map(|percent| t_with(locale, "stats.cacheHit", &[("percent", percent.clone())]));
    if mode == PerformanceUsageMode::Compact {
        return cache_hit_text.map(|cache_hit| {
            pill_model(
                StatId::Usage,
                cache_hit,
                None,
                false,
                String::new(),
                None,
                Vec::new(),
            )
        });
    }
    let total = billed_input_tokens(usage).saturating_add(usage.output_tokens);
    let total_text = t_with(
        locale,
        "message.turnUsage.count",
        &[("count", format_tokens(total, locale))],
    );
    let mut rows = Vec::new();
    if let Some(cache_hit) = cache_hit {
        rows.push(StatDialogRow {
            label: t(locale, "message.turnUsage.cacheHit"),
            value: format!("{cache_hit}%"),
        });
    }
    rows.push(StatDialogRow {
        label: t(locale, "message.turnUsage.input"),
        value: exact_count(usage.uncached_input_tokens, locale),
    });
    rows.push(StatDialogRow {
        label: t(locale, "message.turnUsage.cacheRead"),
        value: exact_count(usage.cache_read_tokens, locale),
    });
    if usage.cache_write_tokens != 0 {
        rows.push(StatDialogRow {
            label: t(locale, "message.turnUsage.cacheWrite"),
            value: exact_count(usage.cache_write_tokens, locale),
        });
    }
    rows.push(StatDialogRow {
        label: t(locale, "message.turnUsage.output"),
        value: exact_count(usage.output_tokens, locale),
    });
    Some(pill_model(
        StatId::Usage,
        total_text,
        cache_hit_text,
        true,
        t(locale, "stats.dialog.usageTitle"),
        Some(exact_count(total, locale)),
        rows,
    ))
}

/// Dialog open state shared by the two dock pills. At most one is open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ComposerStatsOpen {
    pub activity: bool,
    pub usage: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatsPillGesture {
    Toggle(StatId),
    Close(StatId),
    CloseAll,
}

/// Shell reducer for click, outside-pointer, Escape, and mode transitions.
pub fn apply_stats_pill_gesture(state: &mut ComposerStatsOpen, gesture: StatsPillGesture) {
    match gesture {
        StatsPillGesture::Toggle(stat) => {
            let next = !match stat {
                StatId::Activity => state.activity,
                StatId::Usage => state.usage,
            };
            state.activity = false;
            state.usage = false;
            match stat {
                StatId::Activity => state.activity = next,
                StatId::Usage => state.usage = next,
            }
        }
        StatsPillGesture::Close(StatId::Activity) => state.activity = false,
        StatsPillGesture::Close(StatId::Usage) => state.usage = false,
        StatsPillGesture::CloseAll => *state = ComposerStatsOpen::default(),
    }
}

pub type StatsPillDispatch = Rc<dyn Fn(StatsPillGesture, &mut Window, &mut App)>;

struct StatPillTooltip(SharedString);

impl Render for StatPillTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .px(px(7.0))
            .py(px(3.0))
            .rounded(px(6.0))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .text_size(px(13.0))
            .line_height(px(20.0))
            .child(self.0.clone())
    }
}

fn pill_label(model: &StatPillModel) -> AnyElement {
    let mut row = div()
        .flex()
        .items_center()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis();
    for (index, segment) in model.segments.iter().enumerate() {
        if index > 0 {
            row = row.child(div().mx(px(6.0)).child("·"));
        }
        row = row.child(segment.clone());
    }
    row.into_any_element()
}

fn stat_dialog(model: &StatPillModel, dispatch: &StatsPillDispatch, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    let close = dispatch.clone();
    let stat = model.stat;
    let mut title = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.0))
        .mb(px(8.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.alias_label_primary)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .min_w_0()
                .child(icon(model.stat.icon()).size(14.0))
                .child(model.title.clone()),
        );
    if let Some(value) = &model.title_value {
        title = title.child(div().flex_none().child(value.clone()));
    }
    let rows = model.rows.iter().map(|row| {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .py(px(3.0))
            .child(
                div()
                    .min_w(px(76.0))
                    .text_color(p.alias_label_tertiary)
                    .child(row.label.clone()),
            )
            .child(
                div()
                    .text_color(p.alias_label_secondary)
                    .child(row.value.clone()),
            )
            .into_any_element()
    });
    let panel = div()
        .id(SharedString::from(format!(
            "stats-dialog-{}",
            model.stat.as_str()
        )))
        .absolute()
        .bottom(relative(1.0))
        .left_0()
        .mb(px(8.0))
        .min_w(px(300.0))
        .max_w(px(440.0))
        .p(px(16.0))
        .rounded(px(12.0))
        .bg(p.specific_menu)
        .shadow(cx.theme().elevation_prominent(p.alias_border_l1))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(p.alias_label_secondary)
        .child(title)
        .child(div().h(px(0.5)).mb(px(10.0)).bg(p.alias_border_l2))
        .child(div().flex().flex_col().children(rows))
        .on_mouse_down_out(move |_, window, cx| close(StatsPillGesture::Close(stat), window, cx))
        .into_any_element();
    deferred(panel).into_any_element()
}

fn pinned_stat_tooltip(
    text: &str,
    stat: StatId,
    dispatch: &StatsPillDispatch,
    cx: &App,
) -> AnyElement {
    let palette = cx.theme().palette;
    let close = dispatch.clone();
    let tip = div()
        .id(SharedString::from(format!(
            "composer-stat-tooltip-{}",
            stat.as_str()
        )))
        .absolute()
        .bottom(relative(1.0))
        .left_0()
        .mb(px(6.0))
        .px(px(7.0))
        .py(px(3.0))
        .rounded(px(6.0))
        .bg(palette.alias_tooltip_bg)
        .text_color(palette.alias_tooltip_label)
        .text_size(px(13.0))
        .line_height(px(20.0))
        .whitespace_nowrap()
        .child(text.to_owned())
        .on_mouse_down_out(move |_, window, cx| close(StatsPillGesture::Close(stat), window, cx));
    deferred(tip).into_any_element()
}

/// Render one replacement-compatible dock pill component.
pub fn render_stat_pill(
    model: &StatPillModel,
    open: bool,
    dispatch: &StatsPillDispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let stat = model.stat;
    let click = dispatch.clone();
    let pin = dispatch.clone();
    let escape = dispatch.clone();
    let visual_open = open && model.interactive;
    let mut pill = div()
        .id(SharedString::from(format!(
            "composer-stat-{}",
            stat.as_str()
        )))
        .flex()
        .items_center()
        .gap(px(6.0))
        .max_w_full()
        .px(px(8.0))
        .py(px(1.0))
        .rounded(px(6.0))
        .text_color(if visual_open {
            p.alias_label_secondary
        } else {
            p.alias_label_tertiary
        })
        .when(visual_open, |style| style.bg(p.alias_interactive_bg_hover))
        .text_size(px(12.0))
        .line_height(px(20.0))
        .whitespace_nowrap()
        .child(icon(stat.icon()).size(14.0))
        .child(pill_label(model));
    if model.interactive {
        pill = pill
            .cursor_pointer()
            .focusable()
            .tab_index(0)
            .focus_ring(cx)
            .hover(move |style| {
                style
                    .bg(p.alias_interactive_bg_hover)
                    .text_color(p.alias_label_secondary)
            })
            .on_click(move |_, window, cx| click(StatsPillGesture::Toggle(stat), window, cx))
            .on_key_down(move |event, window, cx| {
                if event.keystroke.key == "escape" {
                    escape(StatsPillGesture::Close(stat), window, cx);
                }
            });
    } else {
        pill = pill
            .cursor_pointer()
            .on_click(move |_, window, cx| pin(StatsPillGesture::Toggle(stat), window, cx));
    }
    let label = SharedString::from(model.text.clone());
    let pill = if open {
        pill
    } else {
        pill.tooltip(move |_, cx| cx.new(|_| StatPillTooltip(label.clone())).into())
    };
    let mut root = div().relative().flex().flex_none().min_w_0().child(pill);
    if open && model.interactive {
        root = root.child(stat_dialog(model, dispatch, cx));
    } else if open {
        root = root.child(pinned_stat_tooltip(&model.text, stat, dispatch, cx));
    }
    root.into_any_element()
}

/// Render the built-in ordered `conversation.composer.dock` entries. `open`
/// is shell-owned so Escape, outside-pointer, and sibling activation implement
/// the shared stat-dialog seat exactly once.
pub fn render_stats_pills(
    activity: Option<&StatPillModel>,
    usage: Option<&StatPillModel>,
    open: ComposerStatsOpen,
    dispatch: &StatsPillDispatch,
    cx: &App,
) -> Vec<AnyElement> {
    let mut entries = Vec::new();
    if let Some(activity) = activity {
        entries.push(render_stat_pill(activity, open.activity, dispatch, cx));
    }
    if let Some(usage) = usage {
        entries.push(render_stat_pill(usage, open.usage, dispatch, cx));
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage() -> TokenUsageProjection {
        TokenUsageProjection {
            uncached_input_tokens: 10,
            output_tokens: 5,
            cache_read_tokens: 90,
            cache_write_tokens: 0,
        }
    }

    #[test]
    fn usage_reading_total_cache_hit_and_exact_rows_match_oracle() {
        let model = usage_pill_model(Some(&usage()), PerformanceUsageMode::Detailed, Locale::En)
            .expect("usage pill");
        assert_eq!(model.segments, ["105 tok", "Cache hit 90%"]);
        assert_eq!(model.text, "105 tok · Cache hit 90%");
        assert_eq!(model.title_value.as_deref(), Some("105 tok"));
        assert!(!model.rows.iter().any(|row| row.label == "Cache write"));
    }

    #[test]
    fn activity_compact_and_detailed_modes_match_oracle() {
        let stats = WindowStats {
            turns: 1,
            steps: 1,
            llm_ms: 3_800,
            ttft_ms: 800,
            ttft_steps: 1,
            decode_ms: 3_000,
            decode_tokens: 60,
            ..WindowStats::default()
        };
        let compact =
            activity_pill_model(stats, PerformanceUsageMode::Compact, Locale::En).unwrap();
        assert_eq!(compact.segments, ["20 tok/s"]);
        assert!(!compact.interactive);
        let detailed =
            activity_pill_model(stats, PerformanceUsageMode::Detailed, Locale::En).unwrap();
        assert_eq!(detailed.segments, ["1 turns 1 steps", "20 tok/s"]);
        assert!(detailed.interactive);
        assert!(detailed.rows.iter().any(|row| row.value == "3.8s"));
    }

    #[test]
    fn sibling_activation_swaps_the_single_open_dialog() {
        let mut open = ComposerStatsOpen::default();
        apply_stats_pill_gesture(&mut open, StatsPillGesture::Toggle(StatId::Activity));
        assert!(open.activity);
        apply_stats_pill_gesture(&mut open, StatsPillGesture::Toggle(StatId::Usage));
        assert!(!open.activity);
        assert!(open.usage);
    }

    #[test]
    fn browser_rows_fallback_counts_settled_steps_and_tool_wall_time() {
        use crate::browser::{
            BrowserAssistantRow, BrowserAssistantTiming, BrowserToolCall, BrowserToolRow,
            BrowserTranscriptRow,
        };

        fn assistant(status: &str, turn: u32, output_tokens: u64) -> BrowserTranscriptRow {
            BrowserTranscriptRow::Assistant(BrowserAssistantRow {
                key: format!("a-{turn}"),
                anchor_seq: turn as f64,
                time: 1.0,
                turn,
                step: 1,
                status: status.to_owned(),
                blocks: Vec::new(),
                usage: Some(serde_json::json!({"outputTokens": output_tokens})),
                provider_metadata: None,
                request_config: None,
                timing: Some(BrowserAssistantTiming {
                    step_start_time: Some(1_000.0),
                    first_token_time: Some(1_800.0),
                    completed_time: 4_800.0,
                }),
                interrupted: false,
            })
        }
        let rows = vec![
            assistant("settled", 1, 60),
            assistant("running", 1, 999),
            BrowserTranscriptRow::Tool(BrowserToolRow {
                key: "t".into(),
                anchor_seq: 2.0,
                call: BrowserToolCall {
                    call_id: "c".into(),
                    parent_call_id: None,
                    name: "read".into(),
                    turn: 1,
                    step: 1,
                    time: 100.0,
                    phase: "settled".into(),
                    args_raw: String::new(),
                    result_seq: None,
                    result_time: Some(350.0),
                    result_content: Vec::new(),
                    is_error: false,
                    error: None,
                    meta: None,
                    sub_calls: Vec::new(),
                },
            }),
        ];
        let stats = derive_stats_from_browser_rows(&rows);
        assert_eq!(
            stats,
            WindowStats {
                turns: 1,
                steps: 1,
                llm_ms: 3_800,
                tool_ms: 250,
                ttft_ms: 800,
                ttft_steps: 1,
                decode_ms: 3_000,
                decode_tokens: 60,
            }
        );
    }
}
