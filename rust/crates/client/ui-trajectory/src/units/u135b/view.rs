//! Native GPUI render adapter for the trajectory ledger and local inspector.
//! Behavior that can be tested without a toolkit lives in `model.rs` and
//! `state.rs`; this file only paints and wires that state.

use std::sync::Arc;

use dsh_ui_prelude::gpui::{
    AnyElement, App, ClickEvent, Context, FontWeight, KeyDownEvent, Render, Rgba, ScrollHandle,
    Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, icon};

use crate::units::u132a::types::{
    TrajectoryCellKind, format_elapsed_seconds, trajectory_record_id,
};

use super::model::{
    DetailTab, RecordState, TableRecord, detail_tabs, format_started_at, generation_time,
    markdown_source, message_source_label, parse_json_container, parse_tool_schema,
    prompt_snapshot, record_attachments, record_presentation, request_error_message, section_label,
    state_of, status_label, throughput, total_time, ttft,
};
use super::state::{ExpansionToggle, TrajectoryTableState, expansion_toggle_for_summary};

fn transparent() -> Rgba {
    Rgba {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    }
}

fn mix(foreground: Rgba, background: Rgba, foreground_ratio: f32) -> Rgba {
    let ratio = foreground_ratio.clamp(0.0, 1.0);
    Rgba {
        r: foreground.r * ratio + background.r * (1.0 - ratio),
        g: foreground.g * ratio + background.g * (1.0 - ratio),
        b: foreground.b * ratio + background.b * (1.0 - ratio),
        a: foreground.a * ratio + background.a * (1.0 - ratio),
    }
}

fn kind_label_key(kind: TrajectoryCellKind) -> &'static str {
    match kind {
        TrajectoryCellKind::System => "kind.system",
        TrajectoryCellKind::User => "kind.user",
        TrajectoryCellKind::Context => "kind.context",
        TrajectoryCellKind::Compacted => "kind.compacted",
        TrajectoryCellKind::Message => "kind.assistant",
        TrajectoryCellKind::Tool => "kind.tool",
        TrajectoryCellKind::Subtool => "kind.subtool",
    }
}

fn kind_colors(kind: TrajectoryCellKind, cx: &App) -> (Rgba, Rgba) {
    let p = cx.theme().palette;
    match kind {
        TrajectoryCellKind::System | TrajectoryCellKind::Compacted => {
            (p.alias_label_secondary, p.alias_bg_module_platform)
        }
        TrajectoryCellKind::User => (
            p.alias_state_business_primary,
            p.alias_state_business_tertiary,
        ),
        TrajectoryCellKind::Context => (
            mix(p.alias_state_success_primary, p.alias_label_secondary, 0.68),
            p.alias_state_success_tertiary,
        ),
        TrajectoryCellKind::Message => (
            mix(
                p.alias_brand_primary_new_colorprimary_new_color,
                p.alias_state_error_secondary,
                0.60,
            ),
            mix(
                mix(
                    p.alias_brand_primary_new_colorprimary_new_color,
                    p.alias_state_error_secondary,
                    0.55,
                ),
                p.alias_bg_layer_1,
                0.15,
            ),
        ),
        TrajectoryCellKind::Tool => (p.alias_state_warn_label, p.alias_state_warn_tertiary),
        TrajectoryCellKind::Subtool => (
            mix(p.alias_state_warn_label, p.alias_label_tertiary, 0.62),
            mix(p.alias_state_warn_tertiary, p.alias_bg_layer_1, 0.58),
        ),
    }
}

fn kind_icon(kind: TrajectoryCellKind) -> AnyElement {
    match kind {
        TrajectoryCellKind::System => icon("settings-outline").size(13.0).into_any_element(),
        TrajectoryCellKind::User => icon("user-outline").size(13.0).into_any_element(),
        TrajectoryCellKind::Context => icon("info-outline").size(13.0).into_any_element(),
        TrajectoryCellKind::Compacted => icon("compact-outline").size(13.0).into_any_element(),
        TrajectoryCellKind::Message => icon("sparkle").size(13.0).into_any_element(),
        // The web oracle uses bespoke wrench/compacted SVG paths. Native stock
        // artwork has no wrench yet, so this render adapter uses the closest
        // official tool glyph until ui-prelude owns the bespoke artwork.
        TrajectoryCellKind::Tool | TrajectoryCellKind::Subtool => {
            icon("code-outline").size(13.0).into_any_element()
        }
    }
}

fn mono_lines(text: &str, cx: &App) -> impl IntoElement {
    let mut out = div()
        .flex()
        .flex_col()
        .w_full()
        .font_family(cx.theme().typography.code_family.clone())
        .text_size(px(12.0))
        .line_height(px(19.0));
    for line in text.lines() {
        out = out.child(div().min_h(px(19.0)).child(line.to_string()));
    }
    out
}

fn payload(text: &str, preview: bool, error: bool, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    div()
        .w_full()
        .px(px(14.0))
        .py(px(if preview { 2.0 } else { 14.0 }))
        .text_color(if error {
            p.alias_state_error_primary
        } else {
            p.alias_label_primary
        })
        .child(mono_lines(text, cx))
        .into_any_element()
}

fn markdown(text: &str, cx: &App) -> AnyElement {
    // GPUI text layout already provides wrapping. Keeping Markdown source visible
    // here is intentional: the full streaming highlighter belongs to the shared
    // Markdown component seam, while raw text fidelity is never lossy.
    div()
        .w_full()
        .px(px(14.0))
        .py(px(10.0))
        .text_size(px(13.0))
        .line_height(px(19.0))
        .text_color(cx.theme().palette.alias_label_primary)
        .child(text.to_string())
        .into_any_element()
}

fn no_payload(text: String, cx: &App) -> AnyElement {
    div()
        .px(px(14.0))
        .py(px(18.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(cx.theme().palette.alias_label_tertiary)
        .child(text)
        .into_any_element()
}

fn overview_row(label: String, value: String, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    div()
        .flex()
        .min_h(px(22.0))
        .px(px(14.0))
        .items_center()
        .child(
            div()
                .w(px(94.0))
                .flex_none()
                .text_color(p.alias_label_tertiary)
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(p.alias_label_primary)
                .child(value),
        )
        .into_any_element()
}

#[derive(Clone, Default)]
pub struct TrajectoryTableCallbacks {
    pub on_selected_index_change: Option<Arc<dyn Fn(Option<u32>) + Send + Sync>>,
    pub on_record_select: Option<Arc<dyn Fn(u32) + Send + Sync>>,
    pub on_clear_selection: Option<Arc<dyn Fn() + Send + Sync>>,
    pub on_load_older: Option<Arc<dyn Fn() + Send + Sync>>,
    pub on_toggle_turn: Option<Arc<dyn Fn(u32) + Send + Sync>>,
    pub on_toggle_assistant: Option<Arc<dyn Fn(String) + Send + Sync>>,
    pub on_toggle_tool: Option<Arc<dyn Fn(String) + Send + Sync>>,
}

/// GPUI entity for the dense trajectory ledger.
pub struct TrajectoryTableView {
    pub state: TrajectoryTableState,
    pub callbacks: TrajectoryTableCallbacks,
    table_scroll: ScrollHandle,
    detail_scroll: ScrollHandle,
}

impl TrajectoryTableView {
    pub fn new(state: TrajectoryTableState) -> Self {
        Self {
            state,
            callbacks: TrajectoryTableCallbacks::default(),
            table_scroll: ScrollHandle::new(),
            detail_scroll: ScrollHandle::new(),
        }
    }

    pub fn with_callbacks(mut self, callbacks: TrajectoryTableCallbacks) -> Self {
        self.callbacks = callbacks;
        self
    }

    pub fn update_state(&mut self, state: TrajectoryTableState, cx: &mut Context<Self>) {
        self.state = state;
        cx.notify();
    }

    fn apply_expansion_toggle(&self, toggle: ExpansionToggle) {
        match toggle {
            ExpansionToggle::Turn(turn) => {
                if let Some(callback) = &self.callbacks.on_toggle_turn {
                    callback(turn);
                }
            }
            ExpansionToggle::Assistant(id) => {
                if let Some(callback) = &self.callbacks.on_toggle_assistant {
                    callback(id);
                }
            }
            ExpansionToggle::Tool(id) => {
                if let Some(callback) = &self.callbacks.on_toggle_tool {
                    callback(id);
                }
            }
        }
    }

    fn select_index(&mut self, index: u32) {
        let changed = self.state.select_record(index);
        if changed {
            if let Some(callback) = &self.callbacks.on_record_select {
                callback(index);
            }
        }
        if let Some(callback) = &self.callbacks.on_selected_index_change {
            callback(self.state.selected_index());
        }
    }

    fn toggle_target(&mut self, record: &TableRecord) {
        if let Some(turn) = record.turn {
            if self.state.collapsed_turns.contains(&turn) {
                if let Some(callback) = &self.callbacks.on_toggle_turn {
                    callback(turn);
                }
                return;
            }
        }
        if record.cell.kind == TrajectoryCellKind::Message {
            let all = self.state.all_records();
            if !super::model::assistant_tool_calls(&all, record.cell.index).is_empty() {
                if let Some(callback) = &self.callbacks.on_toggle_assistant {
                    callback(trajectory_record_id(&record.cell));
                }
                return;
            }
        }
        if record.turn_start
            && let Some(turn) = record.turn
        {
            let content_count = self
                .state
                .all_records()
                .iter()
                .filter(|candidate| {
                    candidate.turn == Some(turn)
                        && !candidate.cell.request_only
                        && candidate.cell.kind != TrajectoryCellKind::System
                })
                .count();
            if content_count > 1
                && let Some(callback) = &self.callbacks.on_toggle_turn
            {
                callback(turn);
            }
        }
    }

    fn history_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette;
        let busy = self.state.older_busy();
        let label = if busy {
            self.state.t.t("history.loadingEarlier", &[])
        } else {
            self.state.t.t("history.loadEarlier", &[])
        };
        div()
            .id("trajectory-load-older")
            .h(px(29.0))
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .border_b(px(0.5))
            .border_color(p.alias_border_l1)
            .bg(p.alias_bg_layer_1)
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(if busy {
                p.alias_label_tertiary
            } else {
                p.alias_label_secondary
            })
            .when(!busy, |element| {
                element
                    .cursor_pointer()
                    .hover(move |style| {
                        style
                            .bg(p.alias_interactive_bg_hover)
                            .text_color(p.alias_label_primary)
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(callback) = &this.callbacks.on_load_older {
                            callback();
                            this.state.scroll.older_loading = true;
                            cx.notify();
                        }
                    }))
            })
            .child(label)
            .into_any_element()
    }

    fn row(&self, record: TableRecord, position: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette;
        let t = self.state.t;
        let presentation = record_presentation(&record.cell, &t);
        let is_summary = record.collapsed_summary_kind.is_some();
        let is_request_only = record.cell.request_only;
        let selected = !is_summary && self.state.selected_index() == Some(record.cell.index);
        let state = state_of(&record);
        let timeline_outside = self
            .state
            .timeline_focus_indexes
            .as_ref()
            .is_some_and(|matches| !matches.contains(&record.cell.index));
        let height = if is_request_only {
            0.0
        } else if is_summary {
            20.0
        } else {
            30.0
        };
        let mut row = div()
            .id(("trajectory-record", position))
            .flex()
            .w_full()
            .h(px(height))
            .text_size(px(12.0))
            .line_height(px(16.0))
            .border_b(px(if is_request_only { 0.0 } else { 0.5 }))
            .border_color(p.alias_border_l1)
            .bg(if selected {
                p.alias_interactive_bg_active.into()
            } else {
                transparent()
            })
            .when(timeline_outside, |element| element.opacity(0.24));
        if !is_request_only {
            let click_record = record.clone();
            let key_record = click_record.clone();
            row = row
                .tab_index(0)
                .cursor_pointer()
                .hover(move |style| {
                    if selected {
                        style
                    } else {
                        style.bg(p.alias_interactive_bg_hover)
                    }
                })
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    let double =
                        matches!(event, ClickEvent::Mouse(mouse) if mouse.down.click_count == 2);
                    if click_record.collapsed_summary_kind.is_some() {
                        if let Some(toggle) = expansion_toggle_for_summary(&click_record) {
                            this.apply_expansion_toggle(toggle);
                        }
                    } else {
                        this.select_index(click_record.cell.index);
                        if double {
                            this.toggle_target(&click_record);
                        }
                    }
                    cx.notify();
                }))
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                    if event.is_held || !matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        return;
                    }
                    if key_record.collapsed_summary_kind.is_some() {
                        if let Some(toggle) = expansion_toggle_for_summary(&key_record) {
                            this.apply_expansion_toggle(toggle);
                        }
                    } else {
                        this.select_index(key_record.cell.index);
                    }
                    cx.notify();
                }));
        }

        let (kind_fg, kind_bg) = kind_colors(record.cell.kind, cx);
        let mut event_cell = div()
            .relative()
            .flex_none()
            .w(px(122.0))
            .h_full()
            .pl(px(36.0))
            .pr(px(4.0))
            .flex()
            .items_center()
            .justify_end();
        if selected {
            event_cell =
                event_cell.child(div().absolute().left_0().top_0().bottom_0().w(px(3.0)).bg(
                    if record.cell.is_error {
                        p.alias_state_error_primary
                    } else {
                        p.alias_brand_primary_new_colorprimary_new_color
                    },
                ));
        }
        if record.turn_start && !is_summary && !is_request_only {
            event_cell = event_cell.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded_br(px(2.0))
                    .text_size(px(8.0))
                    .line_height(px(10.0))
                    .font_family(cx.theme().typography.code_family.clone())
                    .text_color(p.alias_label_tertiary)
                    .bg(p.alias_bg_module_platform)
                    .child(if let Some(turn) = record.turn {
                        format!("#{turn}")
                    } else {
                        section_label(None, &t)
                    }),
            );
        }
        if !is_summary && !is_request_only {
            event_cell = event_cell.child(
                div()
                    .h(px(19.0))
                    .px(px(5.0))
                    .rounded(px(3.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(2.0))
                    .text_size(px(10.0))
                    .line_height(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(kind_fg)
                    .bg(kind_bg)
                    .child(kind_icon(record.cell.kind))
                    .child(t.t(kind_label_key(record.cell.kind), &[])),
            );
        }

        let mut content_cell = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .pl(px(if record.cell.kind == TrajectoryCellKind::Subtool {
                26.0
            } else {
                4.0
            }))
            .pr(px(8.0))
            .flex()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap();
        if is_request_only {
            // Request-only rows carry only the separator geometry.
        } else if let Some(summary) = &record.collapsed_summary {
            content_cell = content_cell.child(
                div()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .text_color(p.alias_label_secondary)
                    .child(
                        div()
                            .mr(px(6.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.alias_label_tertiary)
                            .child("…"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(summary.clone()),
                    ),
            );
        } else {
            let mut line = div()
                .flex()
                .min_w_0()
                .items_center()
                .overflow_hidden()
                .whitespace_nowrap();
            if presentation.tool_call_only {
                line = line.child(
                    div()
                        .text_color(p.alias_label_tertiary)
                        .child(t.t("record.toolCallOnly", &[])),
                );
            } else if let Some(parts) = &presentation.tool_call_text {
                line = line.child(
                    div()
                        .flex_none()
                        .font_family(cx.theme().typography.code_family.clone())
                        .text_color(p.alias_label_primary)
                        .child(if parts.name.is_empty() {
                            "—".to_string()
                        } else {
                            parts.name.clone()
                        }),
                );
                if let Some(args) = &parts.args {
                    line = line.child(
                        div()
                            .ml(px(if parts.program { 5.0 } else { 7.0 }))
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(if parts.program {
                                p.alias_label_primary
                            } else {
                                p.alias_label_secondary
                            })
                            .child(args.clone()),
                    );
                }
            } else {
                line = line.child(div().min_w_0().overflow_hidden().text_ellipsis().child(
                    if presentation.display_text.is_empty() {
                        "—".to_string()
                    } else {
                        presentation.display_text.clone()
                    },
                ));
            }
            if let Some(result) = presentation.result_text {
                line = line.child(
                    div()
                        .flex()
                        .min_w_0()
                        .items_center()
                        .ml(px(8.0))
                        .text_color(if record.cell.is_error {
                            p.alias_state_error_primary
                        } else {
                            p.alias_label_secondary
                        })
                        .child(
                            div()
                                .mr(px(8.0))
                                .text_color(p.alias_label_caption)
                                .child("→"),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(result),
                        ),
                );
            }
            content_cell = content_cell.child(line);
        }
        let _ = state;
        row.child(event_cell).child(content_cell).into_any_element()
    }

    fn detail_tab_button(
        &self,
        tab: super::model::DetailTabItem,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        div()
            .id(("trajectory-detail-tab", tab.id.as_str().len()))
            .h_full()
            .px(px(9.0))
            .flex()
            .flex_none()
            .items_center()
            .cursor_pointer()
            .text_size(px(12.0))
            .line_height(px(18.0))
            .text_color(if active {
                p.alias_state_business_primary
            } else {
                p.alias_label_tertiary
            })
            .hover(move |style| {
                style
                    .text_color(p.alias_label_primary)
                    .bg(p.alias_interactive_bg_hover)
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.state.activate_tab(tab.id);
                cx.notify();
            }))
            .child(self.state.t.t(tab.label_key, &[]))
            .into_any_element()
    }

    fn payload_for(
        &self,
        record: &TableRecord,
        output: bool,
        preview: bool,
        cx: &App,
    ) -> AnyElement {
        let t = self.state.t;
        let value = if output {
            record.cell.output_detail.as_deref()
        } else {
            record.cell.input_detail.as_deref()
        };
        let missing = if output {
            t.t("record.noResult", &[])
        } else {
            t.t("record.noPayload", &[])
        };
        let Some(value) = value.filter(|value| !value.is_empty()) else {
            return no_payload(missing, cx);
        };
        let error = output && record.cell.is_error;
        if !error && let Some(json) = parse_json_container(value) {
            let pretty = dsh_prelude::serde_json::to_string_pretty(&json)
                .unwrap_or_else(|_| value.to_string());
            return payload(&pretty, preview, false, cx);
        }
        if (output && record.cell.kind == TrajectoryCellKind::Message)
            || (!output
                && matches!(
                    record.cell.kind,
                    TrajectoryCellKind::User | TrajectoryCellKind::Context
                ))
        {
            return markdown(value, cx);
        }
        payload(value, preview, error, cx)
    }

    fn schema(&self, record: &TableRecord, preview: bool, cx: &App) -> AnyElement {
        let t = self.state.t;
        let Some(raw) = record
            .cell
            .schema_detail
            .as_deref()
            .filter(|raw| !raw.is_empty())
        else {
            return no_payload(t.t("record.schemaUnavailable", &[]), cx);
        };
        if let Some(schema) = parse_tool_schema(raw) {
            let pretty = dsh_prelude::serde_json::to_string_pretty(&schema.parameters)
                .unwrap_or_else(|_| schema.parameters.to_string());
            return div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .px(px(14.0))
                        .pt(px(if preview { 2.0 } else { 12.0 }))
                        .pb(px(6.0))
                        .child(
                            div()
                                .font_family(cx.theme().typography.code_family.clone())
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(schema.name),
                        )
                        .child(
                            div()
                                .mt(px(2.0))
                                .text_color(cx.theme().palette.alias_label_secondary)
                                .child(schema.description),
                        ),
                )
                .child(payload(&pretty, preview, false, cx))
                .into_any_element();
        }
        payload(raw, preview, false, cx)
    }

    fn markdown_record_content(
        &self,
        record: &TableRecord,
        rendered: bool,
        preview: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.state.t;
        if !rendered
            && record
                .cell
                .source_blocks
                .as_ref()
                .is_some_and(|blocks| !blocks.is_empty())
        {
            let mut body = div()
                .flex()
                .flex_col()
                .w_full()
                .px(px(14.0))
                .py(px(12.0))
                .gap(px(14.0));
            let attachments = record_attachments(record.cell.source_blocks.as_deref(), &t);
            for (index, block) in record
                .cell
                .source_blocks
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .enumerate()
            {
                let label = t.t(
                    "block.label",
                    &[
                        ("index", &(index + 1).to_string()),
                        ("type", &block.block_type),
                    ],
                );
                let call_id = block.call_id.clone();
                let mut header = div()
                    .flex()
                    .items_center()
                    .gap(px(3.0))
                    .mb(px(3.0))
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .font_family(cx.theme().typography.code_family.clone())
                    .text_color(cx.theme().palette.alias_label_tertiary)
                    .child(label)
                    .id(("trajectory-source-block", index));
                if let Some(call_id) = call_id {
                    header = header
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.open_call_summary(&call_id);
                            cx.notify();
                        }))
                        .child(icon("chevron-right-outline").size(12.0));
                }
                let attachment_text = attachments
                    .iter()
                    .find(|entry| entry.index == index)
                    .map(|entry| format!("{} · {}", entry.name, entry.metadata));
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .child(header)
                        .children(attachment_text.map(|text| div().child(text).into_any_element()))
                        .child(mono_lines(&block.content, cx)),
                );
            }
            return body.into_any_element();
        }
        if let Some(thinking) = record
            .cell
            .thinking_detail
            .as_deref()
            .filter(|v| !v.is_empty())
        {
            if !rendered {
                let source = [Some(thinking), record.cell.output_detail.as_deref()]
                    .into_iter()
                    .flatten()
                    .filter(|value| !value.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                return payload(&source, preview, false, cx);
            }
            let expanded = self.state.thinking_expanded();
            let mut quote = div()
                .mt(px(if preview { 6.0 } else { 14.0 }))
                .ml(px(12.0))
                .mr(px(14.0))
                .pl(px(6.0))
                .border_l(px(2.0))
                .border_color(cx.theme().palette.alias_markdown_citation)
                .text_color(cx.theme().palette.alias_label_secondary)
                .child(
                    div()
                        .id("trajectory-thinking-toggle")
                        .h(px(18.0))
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .cursor_pointer()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(cx.theme().palette.alias_label_tertiary)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let next = !this.state.thinking_expanded();
                            this.state.set_thinking_expanded(next);
                            cx.notify();
                        }))
                        .child(t.t("record.thinking", &[]))
                        .child(icon("chevron-right-outline").size(12.0)),
                );
            if expanded {
                quote = quote.child(markdown(thinking, cx));
            }
            let mut body = div().flex().flex_col().child(quote);
            if let Some(output) = record
                .cell
                .output_detail
                .as_deref()
                .filter(|v| !v.is_empty())
            {
                body = body.child(markdown(output, cx));
            }
            return body.into_any_element();
        }
        let Some(source) = markdown_source(record) else {
            let empty = if super::model::is_tool_call_only(&record.cell, &t) {
                t.t("record.toolCallOnly", &[])
            } else if !record.cell.text.is_empty() {
                record.cell.text.clone()
            } else {
                t.t("record.noContent", &[])
            };
            return no_payload(empty, cx);
        };
        if rendered {
            markdown(source, cx)
        } else {
            payload(source, preview, false, cx)
        }
    }

    fn record_timing(&self, record: &TableRecord, preview: bool, cx: &App) -> AnyElement {
        let t = self.state.t;
        let mut body = div()
            .flex()
            .flex_col()
            .py(px(8.0))
            .text_size(px(12.0))
            .line_height(px(18.0));
        if record.cell.kind == TrajectoryCellKind::Message
            && let Some(metrics) = &record.cell.assistant_metrics
        {
            body = body
                .child(overview_row(
                    t.t("timing.started", &[]),
                    format_started_at(metrics.step_start_time, &t),
                    cx,
                ))
                .child(overview_row(
                    t.t("timing.totalDuration", &[]),
                    total_time(metrics, &t),
                    cx,
                ))
                .child(overview_row(t.t("timing.ttft", &[]), ttft(metrics, &t), cx))
                .child(overview_row(
                    t.t("timing.generation", &[]),
                    generation_time(metrics, &t),
                    cx,
                ))
                .child(overview_row(
                    t.t("timing.throughput", &[]),
                    throughput(metrics, &t),
                    cx,
                ));
        } else {
            body = body
                .child(overview_row(
                    t.t("timing.started", &[]),
                    format_started_at(record.cell.started_at, &t),
                    cx,
                ))
                .child(overview_row(
                    t.t("timing.duration", &[]),
                    format_elapsed_seconds(record.cell.time_seconds, &t),
                    cx,
                ));
            if !preview {
                body = body.child(overview_row(
                    t.t("timing.source", &[]),
                    if record.cell.time_seconds.is_none() {
                        t.t("timing.notAvailable", &[])
                    } else {
                        t.t("timing.sessionTimestamps", &[])
                    },
                    cx,
                ));
            }
        }
        body.into_any_element()
    }

    fn record_overview(&self, record: &TableRecord, cx: &mut Context<Self>) -> AnyElement {
        let t = self.state.t;
        let state = state_of(record);
        let mut overview = div()
            .flex()
            .flex_col()
            .py(px(8.0))
            .text_size(px(12.0))
            .line_height(px(18.0));
        if let Some(source) = &record.cell.message_source {
            overview = overview.child(overview_row(
                t.t("details.source", &[]),
                message_source_label(Some(source), &t),
                cx,
            ));
        }
        overview = overview.child(overview_row(
            t.t("details.status", &[]),
            status_label(state, &t),
            cx,
        ));
        if record.cell.kind == TrajectoryCellKind::Message {
            overview = overview.child(overview_row(
                t.t("usage.tokens", &[]),
                record
                    .cell
                    .output
                    .map(|value| t.t("unit.tokens", &[("value", &value.to_string())]))
                    .unwrap_or_else(|| "—".into()),
                cx,
            ));
        }
        if matches!(
            record.cell.kind,
            TrajectoryCellKind::User | TrajectoryCellKind::Context
        ) {
            overview = overview.child(overview_row(
                t.t("timing.duration", &[]),
                format_elapsed_seconds(record.cell.time_seconds, &t),
                cx,
            ));
        }
        let mut body = div().flex().flex_col().child(overview);
        if super::model::is_markdown_record(record) {
            body = body.child(self.markdown_record_content(record, true, true, cx));
        } else {
            if record
                .cell
                .input_detail
                .as_deref()
                .is_some_and(|v| !v.is_empty())
            {
                body = body.child(self.payload_for(record, false, true, cx));
            }
            if record
                .cell
                .output_detail
                .as_deref()
                .is_some_and(|v| !v.is_empty())
            {
                body = body.child(self.payload_for(record, true, true, cx));
            }
            body = body.child(self.schema(record, true, cx));
            body = body.child(self.record_timing(record, true, cx));
        }
        body.into_any_element()
    }

    fn request_overview(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.state.t;
        let state = self
            .state
            .selected_request_state()
            .unwrap_or(RecordState::Complete);
        let records = self.state.selected_request_records();
        let tools = records
            .iter()
            .filter(|record| record.cell.kind == TrajectoryCellKind::Tool)
            .count();
        let subtools = records
            .iter()
            .filter(|record| record.cell.kind == TrajectoryCellKind::Subtool)
            .count();
        let mut body = div().flex().flex_col().py(px(8.0)).child(overview_row(
            t.t("details.status", &[]),
            status_label(state, &t),
            cx,
        ));
        if let Some(request) = self.state.selected_request_info() {
            if let Some(error) =
                request_error_message(request.error.as_deref(), request.error_code.as_deref(), &t)
            {
                body = body.child(overview_row(t.t("details.failure", &[]), error, cx));
            }
            if let Some(provider) = &request.provider {
                body = body.child(overview_row(
                    t.t("details.provider", &[]),
                    provider.clone(),
                    cx,
                ));
            }
            if let Some(model) = &request.model {
                body = body.child(overview_row(t.t("details.model", &[]), model.clone(), cx));
            }
        }
        body.child(overview_row(
            t.t("details.toolCalls", &[]),
            tools.to_string(),
            cx,
        ))
        .child(overview_row(
            t.t("details.subtoolCalls", &[]),
            subtools.to_string(),
            cx,
        ))
        .into_any_element()
    }

    fn details_pane(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let selected = self.state.selected();
        let request_selected = self.state.selected_request_info().is_some();
        if selected.is_none() && !request_selected {
            return None;
        }
        let p = cx.theme().palette;
        let t = self.state.t;
        let width = self.state.details_width.unwrap_or(380.0).max(320.0);
        let title = if let Some(request) = self.state.selected_request_info() {
            (
                t.t("request.label", &[("request", &request.number.to_string())]),
                section_label(request.turn, &t),
            )
        } else if let Some(record) = &selected {
            (
                t.t(kind_label_key(record.cell.kind), &[]),
                format!("{} · {}", section_label(record.turn, &t), record.group),
            )
        } else {
            (String::new(), String::new())
        };
        let tabs: Vec<_> = if request_selected {
            super::model::REQUEST_TABS
                .iter()
                .copied()
                .filter(|tab| {
                    tab.id != DetailTab::Options
                        || self
                            .state
                            .selected_request_info()
                            .and_then(|r| r.request_config.as_ref())
                            .is_some()
                })
                .collect()
        } else if let Some(record) = &selected {
            detail_tabs(record)
        } else {
            Vec::new()
        };
        let active_tab = self.state.active_tab;
        let mut tab_bar = div()
            .h(px(34.0))
            .w_full()
            .flex()
            .flex_none()
            .px(px(8.0))
            .gap(px(1.0))
            .border_b(px(0.5))
            .border_color(p.alias_border_l2)
            .overflow_hidden();
        for tab in tabs {
            tab_bar = tab_bar.child(self.detail_tab_button(tab, active_tab == tab.id, cx));
        }
        let mut body = div()
            .id("trajectory-detail-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.detail_scroll)
            .pb(px(12.0));
        if request_selected {
            match active_tab {
                DetailTab::Overview => body = body.child(self.request_overview(cx)),
                DetailTab::Options => {
                    if let Some(options) = self
                        .state
                        .selected_request_info()
                        .and_then(|request| request.request_config.as_ref())
                    {
                        let pretty = dsh_prelude::serde_json::to_string_pretty(options)
                            .unwrap_or_else(|_| options.to_string());
                        body = body.child(payload(&pretty, false, false, cx));
                    } else {
                        body = body.child(no_payload(t.t("options.notRecorded", &[]), cx));
                    }
                }
                DetailTab::Usage => {
                    let usage = self.state.selected_request_usage();
                    if let Some(usage) = usage {
                        if let Some(total) = super::model::input_total(&usage) {
                            body = body.child(overview_row(
                                t.t("usage.input", &[]),
                                t.t("unit.tokens", &[("value", &total.to_string())]),
                                cx,
                            ));
                        }
                        if let Some(output) = usage.output {
                            body = body.child(overview_row(
                                t.t("usage.output", &[]),
                                t.t("unit.tokens", &[("value", &output.to_string())]),
                                cx,
                            ));
                        }
                    } else {
                        body = body.child(no_payload(t.t("usage.notReported", &[]), cx));
                    }
                }
                DetailTab::Timing => {
                    if let Some(assistant) = self.state.selected_request_assistant() {
                        body = body.child(self.record_timing(&assistant, false, cx));
                    }
                }
                _ => {}
            }
        } else if let Some(record) = &selected {
            match active_tab {
                DetailTab::Overview => body = body.child(self.record_overview(record, cx)),
                DetailTab::Rendered => {
                    body = body.child(self.markdown_record_content(record, true, false, cx))
                }
                DetailTab::Raw => {
                    body = body.child(self.markdown_record_content(record, false, false, cx))
                }
                DetailTab::Source => {
                    if let Some(source) = &record.cell.message_source {
                        let pretty = dsh_prelude::serde_json::to_string_pretty(source)
                            .unwrap_or_else(|_| source.to_string());
                        body = body.child(payload(&pretty, false, false, cx));
                    } else {
                        body = body.child(no_payload(t.t("source.notRecorded", &[]), cx));
                    }
                }
                DetailTab::Input => body = body.child(self.payload_for(record, false, false, cx)),
                DetailTab::Output => body = body.child(self.payload_for(record, true, false, cx)),
                DetailTab::Schema => body = body.child(self.schema(record, false, cx)),
                DetailTab::Timing => body = body.child(self.record_timing(record, false, cx)),
                DetailTab::SystemPrompt => {
                    let prompt = record
                        .cell
                        .prompt_detail
                        .as_ref()
                        .and_then(prompt_snapshot)
                        .map(|snapshot| snapshot.system)
                        .or_else(|| record.cell.system_prompt_detail.clone())
                        .unwrap_or_default();
                    body = body.child(payload(&prompt, false, false, cx));
                }
                DetailTab::Tools => {
                    let tools = record
                        .cell
                        .prompt_detail
                        .as_ref()
                        .and_then(prompt_snapshot)
                        .map(|snapshot| snapshot.tools)
                        .unwrap_or_default();
                    if tools.is_empty() {
                        body = body.child(no_payload(t.t("record.toolsMissing", &[]), cx));
                    } else {
                        let mut catalog = div().flex().flex_col().py(px(8.0));
                        for tool in tools {
                            let pretty =
                                dsh_prelude::serde_json::to_string_pretty(&tool.parameters)
                                    .unwrap_or_else(|_| tool.parameters.to_string());
                            catalog = catalog.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .border_b(px(0.5))
                                    .border_color(p.alias_border_l1)
                                    .child(
                                        div()
                                            .min_h(px(30.0))
                                            .px(px(12.0))
                                            .flex()
                                            .items_center()
                                            .gap(px(5.0))
                                            .child(icon("code-outline").size(12.0))
                                            .child(
                                                div()
                                                    .font_family(
                                                        cx.theme().typography.code_family.clone(),
                                                    )
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .child(tool.name),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .text_color(p.alias_label_tertiary)
                                                    .child(tool.description),
                                            ),
                                    )
                                    .child(payload(&pretty, true, false, cx)),
                            );
                        }
                        body = body.child(catalog);
                    }
                }
                DetailTab::Diff => {
                    let before = record
                        .cell
                        .previous_prompt_detail
                        .as_ref()
                        .and_then(prompt_snapshot);
                    let after = record.cell.prompt_detail.as_ref().and_then(prompt_snapshot);
                    if let (Some(before), Some(after)) = (before, after) {
                        let lines = super::model::prompt_diff_lines(&before.system, &after.system);
                        let text = lines
                            .into_iter()
                            .map(|line| line.text)
                            .collect::<Vec<_>>()
                            .join("\n");
                        body = body.child(payload(&text, false, false, cx));
                    }
                }
                _ => {}
            }
        }
        Some(
            div()
                .flex()
                .flex_none()
                .flex_col()
                .w(px(width))
                .max_w(px(720.0))
                .min_h_0()
                .h_full()
                .border_l(px(0.5))
                .border_color(p.alias_border_l2)
                .bg(p.alias_bg_layer_1)
                .child(
                    div()
                        .h(px(42.0))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_between()
                        .pl(px(12.0))
                        .pr(px(8.0))
                        .border_b(px(0.5))
                        .border_color(p.alias_border_l2)
                        .child(
                            div()
                                .flex()
                                .min_w_0()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .flex_none()
                                        .text_color(p.alias_label_primary)
                                        .child(title.0),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .font_family(cx.theme().typography.code_family.clone())
                                        .text_size(px(11.0))
                                        .text_color(p.alias_label_tertiary)
                                        .child(title.1),
                                ),
                        )
                        .child(
                            div()
                                .id("trajectory-details-close")
                                .size(px(28.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.0))
                                .cursor_pointer()
                                .text_size(px(18.0))
                                .text_color(p.alias_label_secondary)
                                .hover(move |style| {
                                    style
                                        .text_color(p.alias_label_primary)
                                        .bg(p.alias_interactive_bg_hover)
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.clear_inspector_selection();
                                    if let Some(callback) = &this.callbacks.on_clear_selection {
                                        callback();
                                    }
                                    if let Some(callback) = &this.callbacks.on_selected_index_change
                                    {
                                        callback(None);
                                    }
                                    cx.notify();
                                }))
                                .child("×"),
                        ),
                )
                .child(tab_bar)
                .child(body)
                .into_any_element(),
        )
    }
}

impl Render for TrajectoryTableView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = window;
        let p = cx.theme().palette;
        let records = self
            .state
            .records()
            .into_iter()
            .map(|record| self.state.current_record(&record))
            .collect::<Vec<_>>();
        let mut table = div()
            .id("trajectory-table-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.table_scroll)
            .bg(p.alias_bg_layer_1)
            .text_color(p.alias_label_primary)
            .font_family(cx.theme().typography.text_family.clone());
        if self.state.show_initial_loading() {
            table = table.child(
                div()
                    .h(px(30.0))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .border_b(px(0.5))
                    .border_color(p.alias_border_l2)
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(p.alias_label_secondary)
                    .child(self.state.t.t("history.loadingTrajectory", &[])),
            );
        }
        if self.state.has_older_records {
            table = table.child(self.history_row(cx));
        }
        for (position, record) in records.into_iter().enumerate() {
            table = table.child(self.row(record, position, cx));
        }
        let mut root = div()
            .flex()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .bg(p.alias_bg_layer_1)
            .child(table);
        if let Some(details) = self.details_pane(cx) {
            root = root.child(details);
        }
        root
    }
}
