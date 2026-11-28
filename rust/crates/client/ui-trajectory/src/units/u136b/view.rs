//! Native GPUI adapter for the trajectory ledger and record inspector.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use dsh_ui_prelude::gpui::{
    AnyElement, App, ClickEvent, ClipboardItem, Context, CursorStyle, Div, EventEmitter,
    FocusHandle, Focusable, FontWeight, Hsla, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement, Render, ScrollHandle, SharedString, Styled, Timer, Window, div,
    point, prelude::*, px,
};
use dsh_ui_prelude::markdown::{MarkdownKind, MarkdownNode, Tag, parse};
use dsh_ui_prelude::serde_json::{self, Value as JsonValue};
use dsh_ui_prelude::{ActiveTheme, FocusRing, icon};

use crate::units::u132a::{
    CollapsedSummaryKind, TrajectoryCellKind, TrajectoryCellProps, TrajectoryLocale,
    TrajectorySourceBlock, TrajectoryTurnModel, Translator, VirtualizableTrajectoryRecord,
    code_program, format_elapsed_seconds, group_trajectory_virtual_rows, trajectory_record_id,
    trajectory_virtual_record_key,
};

use super::model::{
    self, BOTTOM_FOLLOW_THRESHOLD_PX, DETAILS_RESIZE_STEP, DetailTab, DetailTabItem,
    HISTORY_LOAD_ROW_HEIGHT_PX, OLDER_LOAD_THRESHOLD_PX, ParentRecords, REQUEST_TABS, RecordState,
    TableRecord, TrajectoryRequestNumber, TrajectoryUsage, VIRTUAL_INITIAL_VIEWPORT_HEIGHT_PX,
    VIRTUAL_OVERSCAN_ROWS, VIRTUALIZATION_THRESHOLD, assistant_tool_calls, clamp_details_width,
    default_tool_request_width, detail_tabs, flatten_records, format_duration_ms, generation_time,
    index_request_boundaries, index_request_boundary_runs, index_request_numbers, input_total,
    is_markdown_record, is_tool_call_only, markdown_source, message_source_label, parent_records,
    parse_json_container, parse_tool_schema, project_records, prompt_diff_lines,
    record_attachments, record_presentation, request_error_message, request_identity, request_key,
    section_label, state_of, status_label, throughput, total_time, ttft, usage_from_assistant,
};

/// External one-shot selection/focus request. A new generation repeats the
/// request for the same record, replacing the oracle's object-identity check.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RecordTarget {
    pub generation: u64,
    pub index: u32,
}

/// Host-owned immutable inputs of the ledger. This is the native equivalent
/// of `TrajectoryTableProps`; user gestures travel back through
/// [`TrajectoryTableEvent`] instead of captured React callbacks.
#[derive(Clone, Debug, Default)]
pub struct TrajectoryTableSnapshot {
    pub turns: Vec<TrajectoryTurnModel>,
    pub request_numbers: Vec<TrajectoryRequestNumber>,
    pub streaming_cells: Vec<TrajectoryCellProps>,
    pub timeline_focus_indexes: Option<BTreeSet<u32>>,
    pub search_match_indexes: Option<BTreeSet<u32>>,
    pub record_selection: Option<RecordTarget>,
    pub record_focus: Option<RecordTarget>,
    pub history_loading: bool,
    pub older_history_loading: bool,
    pub history_start_seq: Option<u64>,
    pub has_older_records: bool,
    pub collapsed_turns: BTreeSet<u32>,
    pub collapsed_assistants: BTreeSet<String>,
    pub collapsed_tools: BTreeSet<String>,
    pub inspect_call_id: Option<String>,
    /// Facade for `watchToolResult`: the host publishes the currently watched
    /// raw values by result seq. Unlike a callback, this keeps the native view
    /// declarative and lets a session projection own subscription lifetime.
    pub live_results: BTreeMap<u64, JsonValue>,
    /// Default wrapping preference owned by the host's string-wrapping store.
    pub string_wrapping_default: bool,
}

/// User-visible actions emitted by the native table. The host performs the
/// state mutation or async history load and returns a new snapshot.
#[derive(Clone, Debug, PartialEq)]
pub enum TrajectoryTableEvent {
    SelectedIndexChanged(Option<u32>),
    RecordSelect(u32),
    LoadOlder,
    ClearSelection,
    ToggleTurn(u32),
    ToggleAssistant(String),
    ToggleTool(String),
    InspectApplied,
    StringWrappingDefaultChanged(bool),
}

#[derive(Clone, Copy, Debug)]
struct DetailsResizeDrag {
    start_x: f32,
    start_width: f32,
    split_width: f32,
    start_tool_request_offset: f32,
}

/// Native turn-aware trajectory ledger. Platform-neutral derivation lives in
/// `model.rs`; this entity owns interaction state, scrolling, and GPUI paint.
pub struct TrajectoryTable {
    focus_handle: FocusHandle,
    translator: Translator,
    snapshot: TrajectoryTableSnapshot,
    selected_record_id: Option<String>,
    selected_request: Option<String>,
    active_tab: DetailTab,
    tab_history: Vec<DetailTab>,
    code_wrapping_on_open: bool,
    thinking_disclosure: Option<(String, bool)>,
    details_width: Option<f32>,
    tool_request_offset: Option<f32>,
    details_drag: Option<DetailsResizeDrag>,
    table_scroll: ScrollHandle,
    detail_scroll: ScrollHandle,
    follows_tail: bool,
    scroll_initialized: bool,
    pending_scroll_record_id: Option<String>,
    applied_record_selection: Option<u64>,
    applied_record_focus: Option<u64>,
    applied_inspect_call_id: Option<String>,
    older_requested: bool,
    copy_notice: Option<(&'static str, String)>,
    copy_generation: u64,
    program_input_state: Option<(String, bool, bool)>,
    expanded_catalog_tools: BTreeSet<String>,
}

impl EventEmitter<TrajectoryTableEvent> for TrajectoryTable {}
impl Focusable for TrajectoryTable {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TrajectoryTable {
    pub fn new(locale: TrajectoryLocale, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            translator: Translator::new(locale),
            snapshot: TrajectoryTableSnapshot::default(),
            selected_record_id: None,
            selected_request: None,
            active_tab: DetailTab::Overview,
            tab_history: vec![DetailTab::Overview],
            code_wrapping_on_open: false,
            thinking_disclosure: None,
            details_width: None,
            tool_request_offset: None,
            details_drag: None,
            table_scroll: ScrollHandle::new(),
            detail_scroll: ScrollHandle::new(),
            follows_tail: true,
            scroll_initialized: false,
            pending_scroll_record_id: None,
            applied_record_selection: None,
            applied_record_focus: None,
            applied_inspect_call_id: None,
            older_requested: false,
            copy_notice: None,
            copy_generation: 0,
            program_input_state: None,
            expanded_catalog_tools: BTreeSet::new(),
        }
    }

    pub fn translator(&self) -> Translator {
        self.translator
    }

    pub fn snapshot(&self) -> &TrajectoryTableSnapshot {
        &self.snapshot
    }

    pub fn selected_index(&self) -> Option<u32> {
        let id = self.selected_record_id.as_deref()?;
        flatten_records(&self.snapshot.turns)
            .into_iter()
            .find(|record| trajectory_record_id(&record.cell) == id)
            .map(|record| record.cell.index)
    }

    /// Replace host-owned inputs. External selection/focus/inspect requests
    /// are consumed exactly once per generation or call id.
    pub fn update_snapshot(&mut self, snapshot: TrajectoryTableSnapshot, cx: &mut Context<Self>) {
        if snapshot.history_start_seq != self.snapshot.history_start_seq {
            self.older_requested = false;
        }
        if !snapshot.older_history_loading
            && snapshot.history_start_seq == self.snapshot.history_start_seq
        {
            // A failed or rejected load re-arms the gesture threshold.
            self.older_requested = false;
        }
        let previous_first_record = flatten_records(&self.snapshot.turns)
            .first()
            .map(|record| trajectory_record_id(&record.cell));
        self.snapshot = snapshot;
        if let Some(previous_first) = previous_first_record {
            let records = flatten_records(&self.snapshot.turns);
            if records
                .first()
                .is_some_and(|record| trajectory_record_id(&record.cell) != previous_first)
            {
                if let Some(anchor_position) = records
                    .iter()
                    .position(|record| trajectory_record_id(&record.cell) == previous_first)
                {
                    let prepended = records[..anchor_position]
                        .iter()
                        .map(TableRecord::virtualizable)
                        .collect::<Vec<_>>();
                    let added_height: f32 = group_trajectory_virtual_rows(prepended)
                        .iter()
                        .map(|row| row.height as f32)
                        .sum();
                    if added_height > 0.0 {
                        let top = -f32::from(self.table_scroll.offset().y) + added_height;
                        self.table_scroll
                            .set_offset(point(self.table_scroll.offset().x, px(-top)));
                        self.follows_tail = false;
                    }
                }
            }
        }
        if let Some(selection) = self.snapshot.record_selection {
            if self.applied_record_selection != Some(selection.generation) {
                self.applied_record_selection = Some(selection.generation);
                self.select_record(selection.index, true, cx);
                self.pending_scroll_record_id = self
                    .find_record(selection.index)
                    .map(|record| trajectory_record_id(&record.cell));
            }
        }
        if let Some(focus) = self.snapshot.record_focus {
            if self.applied_record_focus != Some(focus.generation) {
                self.applied_record_focus = Some(focus.generation);
                self.pending_scroll_record_id = self
                    .find_record(focus.index)
                    .map(|record| trajectory_record_id(&record.cell));
            }
        }
        if let Some(call_id) = self.snapshot.inspect_call_id.clone() {
            if self.applied_inspect_call_id.as_deref() != Some(call_id.as_str()) {
                if let Some(target) = flatten_records(&self.snapshot.turns)
                    .into_iter()
                    .find(|record| record.cell.call_id.as_deref() == Some(call_id.as_str()))
                {
                    self.applied_inspect_call_id = Some(call_id);
                    self.open_record_summary(&target, cx);
                    self.pending_scroll_record_id = Some(trajectory_record_id(&target.cell));
                    cx.emit(TrajectoryTableEvent::InspectApplied);
                }
            }
        }
        self.apply_pending_scroll();
        cx.notify();
    }

    fn t(&self, key: &str) -> String {
        self.translator.text(key)
    }

    fn tp(&self, key: &str, params: &[(&str, &str)]) -> String {
        self.translator.t(key, params)
    }

    fn all_records(&self) -> Vec<TableRecord> {
        flatten_records(&self.snapshot.turns)
    }

    fn find_record(&self, index: u32) -> Option<TableRecord> {
        self.all_records()
            .into_iter()
            .find(|record| record.cell.index == index)
    }

    fn streaming_map(&self) -> BTreeMap<u32, TrajectoryCellProps> {
        self.snapshot
            .streaming_cells
            .iter()
            .cloned()
            .map(|cell| (cell.index, cell))
            .collect()
    }

    fn current_record(
        &self,
        record: &TableRecord,
        streaming: &BTreeMap<u32, TrajectoryCellProps>,
    ) -> TableRecord {
        let mut record = record.clone();
        if let Some(cell) = streaming.get(&record.cell.index) {
            record.cell = cell.clone();
        }
        record
    }

    fn request_groups(&self) -> BTreeSet<String> {
        self.snapshot
            .request_numbers
            .iter()
            .map(|request| request_key(request.turn, &request.group))
            .collect()
    }

    fn projected_records(&self) -> Vec<TableRecord> {
        project_records(
            &self.all_records(),
            self.snapshot.search_match_indexes.as_ref(),
            &self.snapshot.collapsed_turns,
            &self.snapshot.collapsed_assistants,
            &self.snapshot.collapsed_tools,
            &self.request_groups(),
            self.translator,
        )
    }

    fn selected_template(&self) -> Option<TableRecord> {
        let id = self.selected_record_id.as_deref()?;
        self.all_records()
            .into_iter()
            .find(|record| trajectory_record_id(&record.cell) == id)
    }

    fn selected_record(&self) -> Option<TableRecord> {
        let streaming = self.streaming_map();
        self.selected_template()
            .map(|record| self.current_record(&record, &streaming))
    }

    fn selected_request_info(&self) -> Option<TrajectoryRequestNumber> {
        let identity = self.selected_request.as_deref()?;
        self.snapshot
            .request_numbers
            .iter()
            .find(|request| request_identity(request) == identity)
            .cloned()
    }

    fn emit_selected_index(&self, cx: &mut Context<Self>) {
        cx.emit(TrajectoryTableEvent::SelectedIndexChanged(
            self.selected_index(),
        ));
    }

    fn activate_tab(&mut self, tab: DetailTab, cx: &mut Context<Self>) {
        self.code_wrapping_on_open = self.snapshot.string_wrapping_default;
        self.program_input_state = None;
        self.tab_history.retain(|candidate| *candidate != tab);
        self.tab_history.push(tab);
        self.active_tab = tab;
        cx.notify();
    }

    fn clear_inspector_selection(&mut self, cx: &mut Context<Self>) {
        let had = self.selected_record_id.is_some() || self.selected_request.is_some();
        self.selected_record_id = None;
        self.selected_request = None;
        if had {
            cx.emit(TrajectoryTableEvent::SelectedIndexChanged(None));
        }
        cx.notify();
    }

    fn clear_all_selections(&mut self, cx: &mut Context<Self>) {
        self.clear_inspector_selection(cx);
        cx.emit(TrajectoryTableEvent::ClearSelection);
    }

    fn select_record(&mut self, index: u32, report_user_selection: bool, cx: &mut Context<Self>) {
        self.code_wrapping_on_open = self.snapshot.string_wrapping_default;
        self.program_input_state = None;
        let record = self.find_record(index);
        if report_user_selection {
            cx.emit(TrajectoryTableEvent::RecordSelect(index));
        }
        self.selected_request = None;
        self.selected_record_id = record
            .as_ref()
            .map(|record| trajectory_record_id(&record.cell));
        if let Some(record) = record {
            let tabs = detail_tabs(&record);
            let available: BTreeSet<DetailTab> = tabs.iter().map(|tab| tab.id).collect();
            let recent = self
                .tab_history
                .iter()
                .rev()
                .copied()
                .find(|tab| available.contains(tab));
            self.active_tab = recent
                .or_else(|| tabs.first().map(|tab| tab.id))
                .unwrap_or(DetailTab::Overview);
        }
        self.emit_selected_index(cx);
        cx.notify();
    }

    fn select_request(&mut self, identity: String, tab: DetailTab, cx: &mut Context<Self>) {
        self.selected_record_id = None;
        self.selected_request = Some(identity);
        self.activate_tab(tab, cx);
        cx.emit(TrajectoryTableEvent::SelectedIndexChanged(None));
    }

    fn open_record_summary(&mut self, target: &TableRecord, cx: &mut Context<Self>) {
        if let Some(turn) = target.turn {
            if self.snapshot.collapsed_turns.contains(&turn) {
                cx.emit(TrajectoryTableEvent::ToggleTurn(turn));
            }
        }
        let all = self.all_records();
        let target_at = all
            .iter()
            .position(|record| record.cell.index == target.cell.index)
            .unwrap_or(0);
        if target.cell.kind == TrajectoryCellKind::Subtool {
            for candidate in all[..target_at].iter().rev() {
                if candidate.cell.kind == TrajectoryCellKind::Subtool {
                    continue;
                }
                if candidate.cell.kind == TrajectoryCellKind::Tool {
                    let id = trajectory_record_id(&candidate.cell);
                    if self.snapshot.collapsed_tools.contains(&id) {
                        cx.emit(TrajectoryTableEvent::ToggleTool(id));
                    }
                }
                break;
            }
        }
        if matches!(
            target.cell.kind,
            TrajectoryCellKind::Tool | TrajectoryCellKind::Subtool
        ) {
            for candidate in all[..target_at].iter().rev() {
                if candidate.turn != target.turn {
                    break;
                }
                if candidate.cell.kind != TrajectoryCellKind::Message {
                    continue;
                }
                let id = trajectory_record_id(&candidate.cell);
                if self.snapshot.collapsed_assistants.contains(&id) {
                    cx.emit(TrajectoryTableEvent::ToggleAssistant(id));
                }
                break;
            }
        }
        self.selected_request = None;
        self.selected_record_id = Some(trajectory_record_id(&target.cell));
        self.activate_tab(DetailTab::Overview, cx);
        self.emit_selected_index(cx);
    }

    fn open_call_summary(&mut self, call_id: &str, cx: &mut Context<Self>) {
        if let Some(target) = self
            .all_records()
            .into_iter()
            .find(|record| record.cell.call_id.as_deref() == Some(call_id))
        {
            self.open_record_summary(&target, cx);
        }
    }

    fn expand_summary(
        &mut self,
        record: &TableRecord,
        kind: CollapsedSummaryKind,
        cx: &mut Context<Self>,
    ) {
        match kind {
            CollapsedSummaryKind::Turn => {
                if let Some(turn) = record.turn {
                    cx.emit(TrajectoryTableEvent::ToggleTurn(turn));
                }
            }
            CollapsedSummaryKind::Tool => cx.emit(TrajectoryTableEvent::ToggleTool(
                trajectory_record_id(&record.cell),
            )),
            CollapsedSummaryKind::Assistant => cx.emit(TrajectoryTableEvent::ToggleAssistant(
                trajectory_record_id(&record.cell),
            )),
        }
    }

    fn apply_pending_scroll(&mut self) {
        let Some(id) = self.pending_scroll_record_id.clone() else {
            return;
        };
        let records = self.projected_records();
        let Some(_position) = records.iter().position(|record| {
            trajectory_record_id(&record.cell) == id && record.collapsed_summary.is_none()
        }) else {
            return;
        };
        let virtualizable: Vec<_> = records.iter().map(TableRecord::virtualizable).collect();
        let rows = group_trajectory_virtual_rows(virtualizable);
        let mut y = if self.snapshot.has_older_records {
            HISTORY_LOAD_ROW_HEIGHT_PX
        } else {
            0.0
        };
        let mut found = false;
        'rows: for row in &rows {
            for entry in &row.entries {
                if trajectory_record_id(&entry.record.cell) == id
                    && entry.record.collapsed_summary_kind.is_none()
                {
                    found = true;
                    break 'rows;
                }
            }
            y += row.height as f32;
        }
        if !found {
            return;
        }
        let viewport = self.table_scroll.bounds().size.height;
        let viewport = if viewport > px(1.0) {
            f32::from(viewport)
        } else {
            VIRTUAL_INITIAL_VIEWPORT_HEIGHT_PX
        };
        let target = (y + 15.0 - viewport * 0.5).max(0.0);
        self.table_scroll.set_offset(point(px(0.0), px(-target)));
        self.follows_tail = false;
        self.pending_scroll_record_id = None;
    }

    fn toggle_from_double_click(&mut self, record: &TableRecord, cx: &mut Context<Self>) -> bool {
        if record.collapsed_summary.is_some() || record.cell.request_only {
            return false;
        }
        if let Some(turn) = record.turn {
            if self.snapshot.collapsed_turns.contains(&turn) {
                cx.emit(TrajectoryTableEvent::ToggleTurn(turn));
                return true;
            }
        }
        let all = self.all_records();
        if record.cell.kind == TrajectoryCellKind::Message
            && !assistant_tool_calls(&all, record.cell.index).is_empty()
        {
            cx.emit(TrajectoryTableEvent::ToggleAssistant(trajectory_record_id(
                &record.cell,
            )));
            return true;
        }
        if !record.turn_start {
            return false;
        }
        let Some(turn) = record.turn else {
            return false;
        };
        let content_count = all
            .iter()
            .filter(|candidate| {
                candidate.turn == Some(turn)
                    && !candidate.cell.request_only
                    && candidate.cell.kind != TrajectoryCellKind::System
            })
            .count();
        if content_count <= 1 {
            return false;
        }
        cx.emit(TrajectoryTableEvent::ToggleTurn(turn));
        true
    }

    fn copy_text(&mut self, key: &'static str, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copy_notice = Some((key, String::new()));
        self.copy_generation = self.copy_generation.wrapping_add(1);
        let generation = self.copy_generation;
        cx.spawn(async move |view, cx| {
            Timer::after(Duration::from_millis(1_500)).await;
            let _ = view.update(cx, |this, cx| {
                if this.copy_generation == generation {
                    this.copy_notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn copy_button(
        &mut self,
        key: &'static str,
        text: String,
        label: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let _ = label;
        let copied = self
            .copy_notice
            .as_ref()
            .is_some_and(|(owner, _)| *owner == key);
        div()
            .id(SharedString::from(format!("trajectory-copy-{key}")))
            .flex_none()
            .size(px(18.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.0))
            .text_color(if copied {
                cx.theme().palette.alias_state_success_primary
            } else {
                cx.theme().palette.alias_label_tertiary
            })
            .cursor_pointer()
            .hover(|button| button.bg(cx.theme().palette.alias_interactive_bg_hover))
            .child(
                icon(if copied {
                    "check-outline"
                } else {
                    "copy-outline"
                })
                .size(12.0),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.copy_text(key, text.clone(), cx);
                cx.stop_propagation();
            }))
            .into_any_element()
    }

    fn apply_scroll_tail_state(&mut self, cx: &mut Context<Self>) {
        let position_top = -f32::from(self.table_scroll.offset().y);
        let bottom = f32::from(self.table_scroll.max_offset().height);
        self.follows_tail = bottom - position_top <= BOTTOM_FOLLOW_THRESHOLD_PX;
        if self.snapshot.has_older_records
            && position_top <= OLDER_LOAD_THRESHOLD_PX
            && !self.snapshot.older_history_loading
            && !self.older_requested
        {
            self.older_requested = true;
            cx.emit(TrajectoryTableEvent::LoadOlder);
        }
    }
}

fn key_color(kind: TrajectoryCellKind, cx: &App) -> Hsla {
    let p = cx.theme().palette;
    match kind {
        TrajectoryCellKind::System => p.alias_label_tertiary.into(),
        TrajectoryCellKind::User => p.alias_state_business_primary.into(),
        TrajectoryCellKind::Context => p.alias_state_success_primary.into(),
        TrajectoryCellKind::Compacted => p.alias_label_caption.into(),
        TrajectoryCellKind::Message => p.alias_chart_messages.into(),
        TrajectoryCellKind::Tool | TrajectoryCellKind::Subtool => p.alias_state_warn_primary.into(),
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

fn kind_icon(kind: TrajectoryCellKind, color: Hsla) -> AnyElement {
    match kind {
        TrajectoryCellKind::System => icon("settings-outline")
            .size(13.)
            .color(color)
            .into_any_element(),
        TrajectoryCellKind::User => icon("user-outline")
            .size(13.)
            .color(color)
            .into_any_element(),
        TrajectoryCellKind::Context => icon("info-outline")
            .size(13.)
            .color(color)
            .into_any_element(),
        TrajectoryCellKind::Compacted => icon("archive-check-outline")
            .size(13.)
            .color(color)
            .into_any_element(),
        TrajectoryCellKind::Message => icon("sparkle").size(13.).color(color).into_any_element(),
        TrajectoryCellKind::Tool | TrajectoryCellKind::Subtool => icon("code-outline")
            .size(13.)
            .color(color)
            .into_any_element(),
    }
}

fn state_dot(state: RecordState, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    let color: Hsla = match state {
        RecordState::Complete => p.alias_state_success_primary.into(),
        RecordState::Running => p.alias_label_tertiary.into(),
        RecordState::Error => p.alias_state_error_primary.into(),
    };
    div()
        .flex_none()
        .size(px(10.0))
        .child(div().absolute().inset(px(2.5)).rounded_full().bg(color))
        .into_any_element()
}

fn inline_text(nodes: &[MarkdownNode], out: &mut String) {
    for node in nodes {
        match &node.kind {
            MarkdownKind::Text(text) | MarkdownKind::InlineCode(text) => out.push_str(text),
            MarkdownKind::CodeBlock { text, .. } => out.push_str(text),
            MarkdownKind::SoftBreak | MarkdownKind::HardBreak => out.push('\n'),
            MarkdownKind::Rule => out.push_str("---"),
            MarkdownKind::TaskMarker(checked) => {
                out.push_str(if *checked { "[x] " } else { "[ ] " })
            }
            MarkdownKind::FootnoteReference(name) => {
                out.push('[');
                out.push_str(name);
                out.push(']');
            }
            MarkdownKind::Container(_) => inline_text(&node.children, out),
        }
    }
}

fn markdown_element(text: &str, compact: bool, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    let theme = cx.theme();
    let mut column = div()
        .flex()
        .flex_col()
        .gap(px(if compact { 6.0 } else { 10.0 }));
    for node in parse(text) {
        let mut body = String::new();
        inline_text(&node.children, &mut body);
        let element = match &node.kind {
            MarkdownKind::Container(Tag::Heading { level, .. }) => {
                let size = match level {
                    dsh_ui_prelude::markdown::HeadingLevel::H1 => 20.0,
                    dsh_ui_prelude::markdown::HeadingLevel::H2 => 17.0,
                    dsh_ui_prelude::markdown::HeadingLevel::H3 => 15.0,
                    _ => 13.0,
                };
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(size))
                    .line_height(px(size + 5.0))
                    .text_color(p.alias_label_primary)
                    .child(body)
                    .into_any_element()
            }
            MarkdownKind::CodeBlock { text, .. } => div()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(4.0))
                .border(px(0.5))
                .border_color(p.alias_border_l1)
                .bg(p.alias_markdown_code_block)
                .font_family(theme.typography.code_family.clone())
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(p.alias_label_primary)
                .whitespace_normal()
                .child(text.clone())
                .into_any_element(),
            MarkdownKind::Container(Tag::BlockQuote(_)) => div()
                .pl(px(8.0))
                .border_l(px(2.0))
                .border_color(p.alias_border_l3)
                .text_color(p.alias_label_secondary)
                .child(body)
                .into_any_element(),
            MarkdownKind::Container(Tag::List(_)) | MarkdownKind::Container(Tag::Item) => div()
                .pl(px(12.0))
                .text_color(p.alias_label_primary)
                .child(format!("• {body}"))
                .into_any_element(),
            MarkdownKind::Rule => div()
                .h(px(1.0))
                .w_full()
                .bg(p.alias_border_l2)
                .into_any_element(),
            _ => {
                if body.trim().is_empty() {
                    div().into_any_element()
                } else {
                    div()
                        .text_size(px(if compact { 11.0 } else { 12.0 }))
                        .line_height(px(if compact { 16.0 } else { 18.0 }))
                        .text_color(p.alias_label_primary)
                        .child(body)
                        .into_any_element()
                }
            }
        };
        column = column.child(element);
    }
    column.into_any_element()
}

fn json_text(value: &JsonValue) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

fn json_tree_facade(value: &JsonValue, preview: bool, cx: &App) -> AnyElement {
    // Cross-lane facade: the interactive JsonTree owner is a separate
    // migration unit. This renderer preserves the exact JSON payload,
    // indentation, wrapping bounds, palette, and monospaced presentation; its
    // expansion/copy gestures are documented integration debt rather than
    // silently reimplemented with divergent semantics.
    let p = cx.theme().palette;
    let theme = cx.theme();
    let text = json_text(value);
    let shown = if preview {
        text.lines().take(12).collect::<Vec<_>>().join("\n")
    } else {
        text
    };
    div()
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(4.0))
        .border(px(0.5))
        .border_color(p.alias_border_l1)
        .bg(p.alias_bg_layer_2)
        .font_family(theme.typography.code_family.clone())
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(p.alias_label_primary)
        .whitespace_normal()
        .child(shown)
        .into_any_element()
}

fn payload_pre(text: &str, error: bool, preview: bool, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    let theme = cx.theme();
    div()
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(4.0))
        .border(px(0.5))
        .border_color(if error {
            p.alias_state_error_primary
        } else {
            p.alias_border_l1
        })
        .bg(if error {
            p.alias_bg_mask_1
        } else {
            p.alias_bg_layer_2
        })
        .font_family(theme.typography.code_family.clone())
        .text_size(px(11.0))
        .line_height(px(if preview { 15.0 } else { 16.0 }))
        .text_color(if error {
            p.alias_state_error_primary
        } else {
            p.alias_label_primary
        })
        .whitespace_normal()
        .child(text.to_string())
        .into_any_element()
}

fn no_payload(text: String, cx: &App) -> AnyElement {
    div()
        .px(px(8.0))
        .py(px(8.0))
        .text_size(px(12.0))
        .text_color(cx.theme().palette.alias_label_tertiary)
        .child(text)
        .into_any_element()
}

fn fact_rows(rows: Vec<(String, String, bool)>, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    let mut list = div()
        .flex()
        .flex_col()
        .px(px(12.0))
        .py(px(8.0))
        .gap(px(6.0));
    for (label, value, error) in rows {
        list = list.child(
            div()
                .flex()
                .items_start()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_none()
                        .w(px(112.0))
                        .text_size(px(11.0))
                        .line_height(px(16.0))
                        .text_color(p.alias_label_tertiary)
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(if error {
                            p.alias_state_error_primary
                        } else {
                            p.alias_label_primary
                        })
                        .child(value),
                ),
        );
    }
    list.into_any_element()
}

fn section_header(label: String, cx: &App) -> AnyElement {
    div()
        .flex()
        .items_center()
        .h(px(30.0))
        .px(px(12.0))
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.theme().palette.alias_label_secondary)
        .child(label)
        .into_any_element()
}

fn block_label(index: usize, block_type: &str, t: Translator) -> String {
    t.t(
        "block.label",
        &[("index", &(index + 1).to_string()), ("type", block_type)],
    )
}

fn source_blocks(blocks: &[TrajectorySourceBlock], t: Translator, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    let theme = cx.theme();
    let mut out = div().flex().flex_col().gap(px(8.0)).p(px(12.0));
    for (index, block) in blocks.iter().enumerate() {
        out = out.child(
            div()
                .flex()
                .flex_col()
                .rounded(px(4.0))
                .border(px(0.5))
                .border_color(p.alias_border_l1)
                .child(
                    div()
                        .px(px(8.0))
                        .py(px(4.0))
                        .border_b(px(0.5))
                        .border_color(p.alias_border_l1)
                        .text_size(px(10.0))
                        .text_color(p.alias_label_tertiary)
                        .child(block_label(index, &block.block_type, t)),
                )
                .child(
                    div()
                        .px(px(8.0))
                        .py(px(6.0))
                        .font_family(theme.typography.code_family.clone())
                        .text_size(px(11.0))
                        .line_height(px(16.0))
                        .whitespace_normal()
                        .text_color(p.alias_label_primary)
                        .child(block.content.clone()),
                ),
        );
    }
    out.into_any_element()
}

fn usage_rows(usage: Option<&TrajectoryUsage>, t: Translator, cx: &App) -> AnyElement {
    let Some(usage) = usage else {
        return no_payload(t.text("usage.notReported"), cx);
    };
    let mut rows = Vec::new();
    let total_input = input_total(usage);
    if let Some(total) = total_input {
        rows.push((
            t.text("usage.input"),
            t.t("unit.tokens", &[("value", &format_number(total))]),
            false,
        ));
    }
    if let Some(value) = usage.cache_read {
        rows.push((
            t.text("usage.cached"),
            t.t("unit.tokens", &[("value", &format_number(value))]),
            false,
        ));
    }
    if let Some(value) = usage.cache_write {
        rows.push((
            t.text("usage.cacheCreated"),
            t.t("unit.tokens", &[("value", &format_number(value))]),
            false,
        ));
    }
    if let Some(value) = usage.input {
        rows.push((
            t.text("usage.other"),
            t.t("unit.tokens", &[("value", &format_number(value))]),
            false,
        ));
    }
    if let Some(value) = usage.output {
        rows.push((
            t.text("usage.output"),
            t.t("unit.tokens", &[("value", &format_number(value))]),
            false,
        ));
    }
    if let Some(value) = usage.reasoning {
        rows.push((
            t.text("usage.reasoning"),
            t.t("unit.tokens", &[("value", &format_number(value))]),
            false,
        ));
    }
    if let (Some(output), Some(reasoning)) = (usage.output, usage.reasoning) {
        rows.push((
            t.text("usage.content"),
            t.t(
                "unit.tokens",
                &[("value", &format_number(output - reasoning))],
            ),
            false,
        ));
    }
    fact_rows(rows, cx)
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value}")
    }
}

fn token_rows(cell: &TrajectoryCellProps, t: Translator) -> Vec<(String, String, bool)> {
    let mut rows = vec![(
        t.text("usage.tokens"),
        cell.output.map_or_else(
            || "—".to_string(),
            |value| t.t("unit.tokens", &[("value", &format_number(value))]),
        ),
        false,
    )];
    if let Some(think) = cell.think {
        rows.push((
            t.text("usage.reasoning"),
            t.t("unit.tokens", &[("value", &format_number(think))]),
            false,
        ));
    }
    if let (Some(output), Some(think)) = (cell.output, cell.think) {
        rows.push((
            t.text("usage.content"),
            t.t(
                "unit.tokens",
                &[("value", &format_number((output - think).max(0.0)))],
            ),
            false,
        ));
    }
    rows
}

fn timing_rows(record: &TableRecord, preview: bool, t: Translator) -> Vec<(String, String, bool)> {
    if record.cell.kind == TrajectoryCellKind::Message {
        if let Some(metrics) = &record.cell.assistant_metrics {
            return vec![
                (
                    t.text("timing.started"),
                    model::format_started_at(metrics.step_start_time, t),
                    false,
                ),
                (
                    t.text("timing.totalDuration"),
                    total_time(metrics, t),
                    false,
                ),
                (t.text("timing.ttft"), ttft(metrics, t), false),
                (
                    t.text("timing.generation"),
                    generation_time(metrics, t),
                    false,
                ),
                (t.text("timing.throughput"), throughput(metrics, t), false),
            ];
        }
    }
    let mut rows = vec![
        (
            t.text("timing.started"),
            model::format_started_at(record.cell.started_at, t),
            false,
        ),
        (
            t.text("timing.duration"),
            format_elapsed_seconds(record.cell.time_seconds, &t),
            false,
        ),
    ];
    if !preview {
        rows.push((
            t.text("timing.source"),
            if record.cell.time_seconds.is_none() {
                t.text("timing.notAvailable")
            } else {
                t.text("timing.sessionTimestamps")
            },
            false,
        ));
    }
    rows
}

fn request_timing_rows(
    assistant: Option<&TableRecord>,
    anchor: Option<&TableRecord>,
    request: Option<&TrajectoryRequestNumber>,
    preview: bool,
    t: Translator,
) -> Vec<(String, String, bool)> {
    if let Some(assistant) = assistant {
        return timing_rows(assistant, preview, t);
    }
    if let Some(started) = request.and_then(|request| request.started_at) {
        let duration = request
            .and_then(|request| request.completed_at)
            .map(|completed| ((completed - started) / 1000.0).max(0.0));
        let mut rows = vec![
            (
                t.text("timing.started"),
                model::format_started_at(Some(started), t),
                false,
            ),
            (
                t.text("timing.duration"),
                format_elapsed_seconds(duration, &t),
                false,
            ),
        ];
        if !preview {
            rows.push((
                t.text("timing.source"),
                if duration.is_none() {
                    t.text("timing.sessionTimestampsRunning")
                } else {
                    t.text("timing.sessionTimestamps")
                },
                false,
            ));
        }
        return rows;
    }
    vec![
        (
            t.text("timing.started"),
            model::format_started_at(anchor.and_then(|record| record.cell.started_at), t),
            false,
        ),
        (
            t.text("timing.duration"),
            format_elapsed_seconds(None, &t),
            false,
        ),
    ]
}

fn record_payload(
    record: &TableRecord,
    direction: &'static str,
    preview: bool,
    t: Translator,
    cx: &App,
) -> AnyElement {
    let value = if direction == "input" {
        record.cell.input_detail.as_deref()
    } else {
        record.cell.output_detail.as_deref()
    };
    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return no_payload(
            if direction == "input" {
                t.text("record.noPayload")
            } else {
                t.text("record.noResult")
            },
            cx,
        );
    };
    let error = direction == "output" && record.cell.is_error;
    let json = (!error).then(|| parse_json_container(value)).flatten();
    let single_text_result = direction == "output"
        && record
            .cell
            .output_blocks
            .as_ref()
            .is_some_and(|blocks| blocks.len() == 1 && blocks[0].block_type == "text");
    if single_text_result {
        if let Some(json) = &json {
            return json_tree_facade(json, preview, cx);
        }
    }
    if direction == "output"
        && record.cell.output_blocks.as_ref().is_some_and(|blocks| {
            blocks
                .iter()
                .any(|block| block.attachment.is_some() || !block.content.is_empty())
        })
    {
        let mut out = div().flex().flex_col().gap(px(6.0)).p(px(12.0));
        if error
            && !value.is_empty()
            && !record.cell.output_blocks.as_ref().is_some_and(|blocks| {
                blocks
                    .iter()
                    .any(|block| block.block_type == "text" && !block.content.is_empty())
            })
        {
            out = out.child(payload_pre(value, true, preview, cx));
        }
        if let Some(blocks) = &record.cell.output_blocks {
            for block in blocks {
                if !block.content.is_empty() {
                    out = out.child(payload_pre(&block.content, error, preview, cx));
                }
            }
        }
        return out.into_any_element();
    }
    let markdown = (direction == "input"
        && matches!(
            record.cell.kind,
            TrajectoryCellKind::User | TrajectoryCellKind::Context
        ))
        || (direction == "output" && record.cell.kind == TrajectoryCellKind::Message);
    if markdown && !error {
        return markdown_element(value, false, cx);
    }
    if let Some(json) = &json {
        return json_tree_facade(json, preview, cx);
    }
    payload_pre(value, error, preview, cx)
}

fn record_schema(record: &TableRecord, preview: bool, t: Translator, cx: &App) -> AnyElement {
    let Some(raw) = record
        .cell
        .schema_detail
        .as_deref()
        .filter(|value| !value.is_empty())
    else {
        return no_payload(t.text("record.schemaUnavailable"), cx);
    };
    if let Some(schema) = parse_tool_schema(raw) {
        let mut out = div().flex().flex_col().gap(px(10.0)).p(px(12.0));
        out = out.child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(cx.theme().palette.alias_label_primary)
                        .child(schema.name.clone()),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(cx.theme().palette.alias_label_secondary)
                        .child(schema.description.clone()),
                ),
        );
        out = out.child(section_header(t.text("record.parameters"), cx));
        out = out.child(json_tree_facade(
            &JsonValue::Object(schema.parameters),
            preview,
            cx,
        ));
        return out.into_any_element();
    }
    payload_pre(raw, false, preview, cx)
}

fn program_output(record: &TableRecord, t: Translator, cx: &App) -> AnyElement {
    let output = record.cell.output_detail.as_deref().unwrap_or("");
    if output.is_empty() {
        return no_payload(
            if state_of(record) == RecordState::Running {
                t.text("code.running")
            } else {
                t.text("record.noOutput")
            },
            cx,
        );
    }
    if !record.cell.is_error {
        if let Some(json) = parse_json_container(output) {
            return json_tree_facade(&json, false, cx);
        }
    }
    payload_pre(output, record.cell.is_error, false, cx)
}

fn system_prompt_parts(value: Option<&JsonValue>) -> (Option<String>, Option<String>) {
    let Some(value) = value else {
        return (None, None);
    };
    let system = value
        .get("system")
        .and_then(JsonValue::as_str)
        .map(str::to_string);
    let tools = value.get("tools").map(json_text);
    (system, tools)
}

fn prompt_diff_element(
    before: &JsonValue,
    after: &JsonValue,
    t: Translator,
    cx: &App,
) -> AnyElement {
    let (before_system, before_tools) = system_prompt_parts(Some(before));
    let (after_system, after_tools) = system_prompt_parts(Some(after));
    let mut out = div().flex().flex_col().gap(px(14.0)).p(px(12.0));
    let add_section = |title: String, before_text: String, after_text: String, out: Div| -> Div {
        let lines = prompt_diff_lines(&before_text, &after_text);
        if lines.is_empty() {
            return out;
        }
        let p = cx.theme().palette;
        let mut pre = div()
            .flex()
            .flex_col()
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(4.0))
            .bg(p.alias_bg_layer_2);
        for line in lines {
            let (color, bg) = match line.kind {
                model::PromptDiffLineKind::Added => {
                    (p.alias_code_diff_added, Some(p.alias_file_diff_added_bg))
                }
                model::PromptDiffLineKind::Removed => (
                    p.alias_code_diff_deleted,
                    Some(p.alias_file_diff_deleted_bg),
                ),
                model::PromptDiffLineKind::Meta => (p.alias_label_caption, None),
                model::PromptDiffLineKind::Context => (p.alias_label_secondary, None),
            };
            let mut row = div().text_color(color).whitespace_normal();
            if let Some(bg) = bg {
                row = row.bg(bg);
            }
            pre = pre.child(row.child(if line.text.is_empty() {
                " ".to_string()
            } else {
                line.text
            }));
        }
        out.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(div().font_weight(FontWeight::MEDIUM).child(title))
                .child(pre),
        )
    };
    if before_system != after_system {
        out = add_section(
            t.text("record.systemPrompt"),
            before_system.clone().unwrap_or_default(),
            after_system.clone().unwrap_or_default(),
            out,
        );
    }
    if before_tools != after_tools {
        out = add_section(
            t.text("record.tools"),
            before_tools.unwrap_or_default(),
            after_tools.unwrap_or_default(),
            out,
        );
    }
    out.into_any_element()
}

impl TrajectoryTable {
    fn tool_catalog(
        &mut self,
        prompt: Option<&JsonValue>,
        record: &TableRecord,
        t: Translator,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tools = prompt
            .and_then(|value| value.get("tools"))
            .and_then(JsonValue::as_array)
            .cloned()
            .unwrap_or_default();
        if tools.is_empty() {
            return no_payload(t.text("record.toolsMissing"), cx);
        }
        let p = cx.theme().palette;
        let record_id = trajectory_record_id(&record.cell);
        let mut out = div().flex().flex_col().p(px(8.0)).gap(px(4.0));
        for (index, tool) in tools.iter().enumerate() {
            let name = tool
                .get("name")
                .and_then(JsonValue::as_str)
                .unwrap_or_default()
                .to_string();
            let description = tool
                .get("description")
                .and_then(JsonValue::as_str)
                .unwrap_or_default()
                .to_string();
            let key = format!("{record_id}:{index}:{name}");
            let expanded = self.expanded_catalog_tools.contains(&key);
            let toggle_key = key.clone();
            let mut item = div()
                .flex()
                .flex_col()
                .rounded(px(5.0))
                .border(px(0.5))
                .border_color(p.alias_border_l1);
            item = item.child(
                div()
                    .id(SharedString::from(format!(
                        "trajectory-tool-catalog-{record_id}-{index}"
                    )))
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .min_h(px(30.0))
                    .px(px(7.0))
                    .cursor_pointer()
                    .text_size(px(11.0))
                    .hover(|row| row.bg(cx.theme().palette.alias_interactive_bg_hover))
                    .child(
                        icon(if expanded {
                            "chevron-down-outline"
                        } else {
                            "chevron-right-outline"
                        })
                        .size(11.0)
                        .color(p.alias_label_caption),
                    )
                    .child(
                        icon("code-outline")
                            .size(12.0)
                            .color(p.alias_label_tertiary),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.alias_label_primary)
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_color(p.alias_label_tertiary)
                            .child(description.clone()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.expanded_catalog_tools.remove(&toggle_key) {
                            this.expanded_catalog_tools.insert(toggle_key.clone());
                        }
                        cx.notify();
                        cx.stop_propagation();
                    })),
            );
            if expanded {
                let mut definition = div()
                    .flex()
                    .flex_col()
                    .gap(px(7.0))
                    .px(px(24.0))
                    .py(px(8.0))
                    .border_t(px(0.5))
                    .border_color(p.alias_border_l1);
                if !description.is_empty() {
                    definition = definition.child(
                        div()
                            .text_size(px(11.0))
                            .line_height(px(16.0))
                            .text_color(p.alias_label_secondary)
                            .child(description.clone()),
                    );
                }
                if let Some(parameters) = tool.get("parameters") {
                    definition = definition.child(json_tree_facade(parameters, false, cx));
                }
                item = item.child(definition);
            }
            out = out.child(item);
        }
        out.into_any_element()
    }

    fn program_input(
        &mut self,
        record: &TableRecord,
        preview: bool,
        t: Translator,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(program) = code_program(&record.cell) else {
            return record_payload(record, "input", preview, t, cx);
        };
        let p = cx.theme().palette;
        let code_family = cx.theme().typography.code_family.clone();
        let record_id = format!(
            "{}:{}",
            trajectory_record_id(&record.cell),
            if preview { "preview" } else { "full" },
        );
        let (wrapped, show_json) = self
            .program_input_state
            .as_ref()
            .filter(|(owner, _, _)| owner == &record_id)
            .map(|(_, wrapped, show_json)| (*wrapped, *show_json && !preview))
            .unwrap_or((self.code_wrapping_on_open, false));

        let wrap_record = record_id.clone();
        let wrap_button = div()
            .id("trajectory-program-wrap")
            .flex_none()
            .size(px(18.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.0))
            .text_color(if wrapped {
                p.alias_state_business_primary
            } else {
                p.alias_label_tertiary
            })
            .cursor_pointer()
            .hover(|button| button.bg(cx.theme().palette.alias_interactive_bg_hover))
            .child(icon("wrap-lines-outline").size(12.0))
            .on_click(cx.listener(move |this, _, _, cx| {
                let current = this
                    .program_input_state
                    .as_ref()
                    .filter(|(owner, _, _)| owner == &wrap_record)
                    .map(|(_, wrapped, show_json)| (*wrapped, *show_json))
                    .unwrap_or((this.code_wrapping_on_open, false));
                let next = !current.0;
                this.program_input_state = Some((wrap_record.clone(), next, current.1));
                cx.emit(TrajectoryTableEvent::StringWrappingDefaultChanged(next));
                cx.notify();
                cx.stop_propagation();
            }));

        let json_record = record_id.clone();
        let json_button = div()
            .id("trajectory-program-json")
            .flex_none()
            .size(px(18.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.0))
            .text_color(if show_json {
                p.alias_state_business_primary
            } else {
                p.alias_label_tertiary
            })
            .cursor_pointer()
            .hover(|button| button.bg(cx.theme().palette.alias_interactive_bg_hover))
            .child(icon("code-outline").size(12.0))
            .on_click(cx.listener(move |this, _, _, cx| {
                let current = this
                    .program_input_state
                    .as_ref()
                    .filter(|(owner, _, _)| owner == &json_record)
                    .map(|(_, wrapped, show_json)| (*wrapped, *show_json))
                    .unwrap_or((this.code_wrapping_on_open, false));
                this.program_input_state = Some((json_record.clone(), current.0, !current.1));
                cx.notify();
                cx.stop_propagation();
            }));

        let copy_text = if show_json {
            program.raw_input.clone()
        } else {
            program.source.clone()
        };
        let copy_label = if show_json {
            t.text("copy.json")
        } else {
            t.text("code.copySource")
        };
        let copy_button = self.copy_button("program-input", copy_text, copy_label, cx);
        let language = program.language.map_or(String::new(), |language| {
            format!("{language:?}").to_lowercase()
        });
        let mut actions = div().flex().items_center().gap(px(3.0));
        if !show_json && !language.is_empty() {
            actions = actions.child(
                div()
                    .px(px(3.0))
                    .text_size(px(10.0))
                    .text_color(p.alias_label_tertiary)
                    .child(language),
            );
        }
        if !show_json {
            actions = actions.child(wrap_button);
        }
        if !preview {
            actions = actions.child(json_button);
        }
        actions = actions.child(copy_button);

        let body = if show_json {
            json_tree_facade(&JsonValue::Object(program.arguments.clone()), preview, cx)
        } else {
            let mut lines = div().flex().flex_col();
            for (index, line) in program.source.lines().enumerate() {
                lines = lines.child(
                    div()
                        .flex()
                        .child(
                            div()
                                .flex_none()
                                .w(px(34.0))
                                .text_right()
                                .pr(px(8.0))
                                .text_color(p.alias_label_caption)
                                .child((index + 1).to_string()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .when(wrapped, |line| line.whitespace_normal())
                                .when(!wrapped, |line| line.whitespace_nowrap())
                                .child(line.to_string()),
                        ),
                );
            }
            div()
                .id(SharedString::from(format!(
                    "program-input-body-{}",
                    record.cell.index
                )))
                .p(px(8.0))
                .when(!wrapped, |body| body.overflow_x_scroll())
                .font_family(code_family)
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(p.alias_label_primary)
                .child(lines)
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(32.0))
                    .px(px(12.0))
                    .border_b(px(0.5))
                    .border_color(p.alias_border_l1)
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.alias_label_secondary)
                            .child(t.text("code.source")),
                    )
                    .child(actions),
            )
            .child(body)
            .into_any_element()
    }

    fn assistant_block_accessories(
        &mut self,
        record: &TableRecord,
        preview: bool,
        t: Translator,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(blocks) = &record.cell.source_blocks else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if record.cell.kind == TrajectoryCellKind::Message {
            for (index, call) in blocks
                .iter()
                .filter(|block| block.block_type == "tool-call")
                .enumerate()
            {
                let call_id = call.call_id.clone();
                out.push(
                    div()
                        .id(("assistant-tool-call", index))
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .px(px(6.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .text_size(px(11.0))
                        .text_color(cx.theme().palette.alias_label_secondary)
                        .hover(|row| row.bg(cx.theme().palette.alias_interactive_bg_hover))
                        .cursor(CursorStyle::PointingHand)
                        .child(icon("code-outline").size(12.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .min_w_0()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(cx.theme().palette.alias_label_primary)
                                        .child(
                                            call.tool_name
                                                .clone()
                                                .unwrap_or_else(|| t.text("details.toolCall")),
                                        ),
                                )
                                .when(!call.content.is_empty(), |row| {
                                    row.child(
                                        div()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_color(cx.theme().palette.alias_label_tertiary)
                                            .child(call.content.clone()),
                                    )
                                }),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(call_id) = &call_id {
                                this.open_call_summary(call_id, cx);
                            }
                            cx.stop_propagation();
                        }))
                        .into_any_element(),
                );
            }
        }
        let attachments = record_attachments(Some(blocks), t);
        for attachment in attachments {
            out.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .when(preview, |row| row.max_h(px(44.0)).overflow_hidden())
                    .child(icon("file-outline").size(18.))
                    .child(
                        div().flex().flex_col().child(attachment.name).child(
                            div()
                                .text_size(px(10.0))
                                .text_color(cx.theme().palette.alias_label_tertiary)
                                .child(attachment.metadata),
                        ),
                    )
                    .into_any_element(),
            );
        }
        out
    }

    fn markdown_record_content(
        &mut self,
        record: &TableRecord,
        rendered: bool,
        preview: bool,
        t: Translator,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(blocks) = &record.cell.source_blocks {
            if !blocks.is_empty()
                && blocks.iter().all(|block| {
                    block.block_type == "tool-addition" || block.block_type == "tool-removal"
                })
            {
                return payload_pre(
                    record.cell.input_detail.as_deref().unwrap_or(""),
                    false,
                    preview,
                    cx,
                );
            }
            if !rendered {
                return source_blocks(blocks, t, cx);
            }
        }
        if let Some(thinking) = &record.cell.thinking_detail {
            if !rendered {
                let source = [Some(thinking.clone()), record.cell.output_detail.clone()]
                    .into_iter()
                    .flatten()
                    .filter(|value| !value.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                return payload_pre(&source, false, preview, cx);
            }
            let record_id = trajectory_record_id(&record.cell);
            let thinking_expanded = self
                .thinking_disclosure
                .as_ref()
                .filter(|(owner, _)| owner == &record_id)
                .map(|(_, expanded)| *expanded)
                .unwrap_or_else(|| {
                    record.cell.kind == TrajectoryCellKind::Message && !thinking.trim().is_empty()
                });
            let disclosure_record = record_id.clone();
            let mut column = div().flex().flex_col().gap(px(10.0)).p(px(12.0));
            column = column.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .id(("thinking-toggle", record.cell.index))
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().palette.alias_label_tertiary)
                            .cursor(CursorStyle::PointingHand)
                            .child(t.text("record.thinking"))
                            .child(
                                icon(if thinking_expanded {
                                    "chevron-down-outline"
                                } else {
                                    "chevron-right-outline"
                                })
                                .size(12.0),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.thinking_disclosure =
                                    Some((disclosure_record.clone(), !thinking_expanded));
                                cx.notify();
                                cx.stop_propagation();
                            })),
                    )
                    .when(thinking_expanded, |column| {
                        column.child(markdown_element(thinking, true, cx))
                    }),
            );
            if let Some(output) = &record.cell.output_detail {
                column = column.child(markdown_element(output, false, cx));
            }
            for accessory in self.assistant_block_accessories(record, preview, t, cx) {
                column = column.child(accessory);
            }
            return column.into_any_element();
        }
        let source = markdown_source(record);
        let has_attachments = record.cell.source_blocks.as_ref().is_some_and(|blocks| {
            blocks
                .iter()
                .any(|block| block.attachment.is_some() || block.file.is_some())
        });
        let has_tool_calls =
            record.cell.kind == TrajectoryCellKind::Message
                && record.cell.source_blocks.as_ref().is_some_and(|blocks| {
                    blocks.iter().any(|block| block.block_type == "tool-call")
                });
        if source.is_none() && !has_attachments && !has_tool_calls {
            let empty = if is_tool_call_only(&record.cell, t) {
                t.text("record.toolCallOnly")
            } else if !record.cell.text.is_empty() {
                record.cell.text.clone()
            } else {
                t.text("record.noContent")
            };
            return no_payload(empty, cx);
        }
        if !rendered || (!has_attachments && !has_tool_calls) {
            let source = source.unwrap_or_default();
            return if rendered {
                markdown_element(&source, false, cx)
            } else {
                payload_pre(&source, false, preview, cx)
            };
        }
        let mut column = div().flex().flex_col().gap(px(8.0)).p(px(12.0));
        if let Some(source) = source {
            column = column.child(if rendered {
                markdown_element(&source, false, cx)
            } else {
                payload_pre(&source, false, preview, cx)
            });
        }
        for accessory in self.assistant_block_accessories(record, preview, t, cx) {
            column = column.child(accessory);
        }
        column.into_any_element()
    }

    fn row(
        &mut self,
        record: TableRecord,
        position: usize,
        terminal_boundary: bool,
        active_turn: Option<u32>,
        active_section: Option<usize>,
        request_boundaries: &BTreeMap<String, u32>,
        request_numbers: &std::collections::HashMap<String, u32>,
        request_runs: &std::collections::HashMap<u32, usize>,
        timeline_focus: Option<&BTreeSet<u32>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let t = self.translator;
        let presentation = record_presentation(&record.cell, t);
        let is_summary = record.collapsed_summary_kind.is_some();
        let is_request_only = record.cell.request_only;
        let selected = !is_summary && self.selected_index() == Some(record.cell.index);
        let key = request_key(record.turn, &record.group);
        let request = (!is_summary
            && request_boundaries.get(&key) == Some(&record.cell.index)
            && (record.turn.is_none()
                || !record
                    .turn
                    .is_some_and(|turn| self.snapshot.collapsed_turns.contains(&turn))))
        .then(|| request_numbers.get(&key).copied())
        .flatten();
        let request_info = request.and_then(|number| {
            self.snapshot
                .request_numbers
                .iter()
                .find(|candidate| candidate.number == number)
        });
        let request_selected = request_info.is_some_and(|request_info| {
            self.selected_request.as_deref() == Some(request_identity(request_info).as_str())
        });
        let request_status = request_info
            .and_then(|request_info| request_info.status)
            .or(record.cell.is_error.then_some(RecordState::Error));
        let row_height = if is_request_only {
            if terminal_boundary { 9.0 } else { 0.0 }
        } else if is_summary {
            20.0
        } else {
            30.0
        };
        let mut event = div()
            .relative()
            .flex_none()
            .w(px(if self.translator.locale() == TrajectoryLocale::Zh {
                84.0
            } else {
                122.0
            }))
            .h_full()
            .pl(px(36.0))
            .pr(px(4.0))
            .flex()
            .items_center();
        if let Some(number) = request {
            let label = if request_info
                .is_some_and(|info| info.purpose == super::model::RequestPurpose::Compaction)
            {
                self.tp(
                    "request.labelCompaction",
                    &[("request", &number.to_string())],
                )
            } else {
                self.tp("request.label", &[("request", &number.to_string())])
            };
            let identity = request_info.map(request_identity);
            let run_offset =
                request_runs.get(&record.cell.index).copied().unwrap_or(0) as f32 * 8.0;
            event = event.child(
                div()
                    .id(SharedString::from(format!(
                        "request-boundary-{}",
                        record.cell.index
                    )))
                    .absolute()
                    .top(px(-8.0))
                    .left(px(12.0 + run_offset))
                    .size(px(16.0))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(identity) = identity.clone() {
                            this.select_request(identity, DetailTab::Overview, cx);
                        }
                    }))
                    .child(
                        div()
                            .absolute()
                            .left(px(5.5))
                            .top(px(5.5))
                            .size(px(5.0))
                            .rounded_full()
                            .bg(if request_status == Some(RecordState::Error) {
                                p.alias_state_error_primary
                            } else if request_selected {
                                p.alias_state_business_primary
                            } else {
                                p.alias_label_caption
                            })
                            .border(px(2.0))
                            .border_color(p.alias_bg_layer_1),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(17.0))
                            .top(px(2.0))
                            .px(px(4.0))
                            .h(px(12.0))
                            .rounded(px(2.0))
                            .border(px(0.5))
                            .border_color(p.alias_border_l1)
                            .bg(p.alias_bg_layer_1)
                            .text_size(px(8.0))
                            .line_height(px(11.0))
                            .text_color(p.alias_label_tertiary)
                            .child(label),
                    ),
            );
        }
        if record.turn_start && !is_summary && !is_request_only {
            let active = match record.turn {
                Some(turn) => active_turn == Some(turn),
                None => active_section == Some(record.section),
            };
            event = event.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded_br(px(2.0))
                    .bg(if active {
                        p.alias_interactive_bg_active
                    } else {
                        p.alias_bg_module_platform
                    })
                    .text_size(px(8.0))
                    .line_height(px(10.0))
                    .text_color(if active {
                        p.alias_state_business_primary
                    } else {
                        p.alias_label_tertiary
                    })
                    .child(section_label(record.turn, t)),
            );
        }
        if !is_summary && !is_request_only {
            let color = key_color(record.cell.kind, cx);
            event = event.child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(3.0))
                    .w(px(if self.translator.locale() == TrajectoryLocale::Zh {
                        44.0
                    } else {
                        76.0
                    }))
                    .h(px(19.0))
                    .px(px(5.0))
                    .rounded(px(3.0))
                    .text_size(px(10.0))
                    .line_height(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(kind_icon(record.cell.kind, color))
                    .child(t.text(kind_label_key(record.cell.kind))),
            );
        }

        let mut content = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h_full()
            .px(px(4.0))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_color(p.alias_label_primary);
        if !is_request_only {
            if let Some(summary) = &record.collapsed_summary {
                content = content.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .min_w_0()
                        .child(
                            div()
                                .flex_none()
                                .text_color(p.alias_label_tertiary)
                                .child("…"),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(summary.clone()),
                        ),
                );
            } else {
                let display = if presentation.list_display_text.is_empty() {
                    "—".to_string()
                } else {
                    presentation.list_display_text.clone()
                };
                let mut line = div().flex().items_center().min_w_0().overflow_hidden();
                if let Some(parts) = &presentation.tool_call_text {
                    if parts.program {
                        line = line
                            .child(icon("code-outline").size(12.).color(p.alias_label_caption))
                            .child(div().w(px(3.0)));
                    }
                }
                line = line.child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .when(presentation.tool_call_only, |el| {
                            el.text_color(p.alias_label_caption)
                        })
                        .child(display),
                );
                if let Some(result) = &presentation.result_text {
                    line = line.child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(3.0))
                            .ml(px(4.0))
                            .text_color(if record.cell.is_error {
                                p.alias_state_error_primary
                            } else {
                                p.alias_label_tertiary
                            })
                            .child("→")
                            .child(
                                div()
                                    .max_w(px(360.0))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .child(result.clone()),
                            ),
                    );
                }
                content = content.child(line);
            }
        }

        let outside_focus =
            !is_summary && timeline_focus.is_some_and(|focus| !focus.contains(&record.cell.index));
        let row_id = trajectory_virtual_record_key(&VirtualizableTrajectoryRecord {
            cell: record.cell.clone(),
            collapsed_summary_kind: record.collapsed_summary_kind,
        });
        let mut row = div()
            .id(SharedString::from(format!("trajectory-row-{row_id}")))
            .relative()
            .flex()
            .h(px(row_height))
            .border_b(px(if is_request_only { 0.0 } else { 0.5 }))
            .border_color(p.alias_border_l1)
            .text_size(px(12.0))
            .line_height(px(18.0))
            .when(selected, |row| row.bg(p.alias_interactive_bg_active))
            .when(outside_focus, |row| row.opacity(0.24))
            .when(record.turn_start && position > 0, |row| {
                row.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(2.0))
                        .bg(p.alias_border_l1),
                )
            })
            .child(event)
            .child(content);
        if record.turn.is_some() && active_turn == record.turn {
            row = row.child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(-1.0))
                    .bottom(px(if record.turn_end { 0.0 } else { -1.0 }))
                    .w(px(2.0))
                    .bg(if record.cell.is_error {
                        p.alias_state_error_primary
                    } else {
                        p.alias_trajectory_accent
                    })
                    .opacity(0.22),
            );
        }
        if selected {
            row = row.child(div().absolute().left_0().top_0().bottom_0().w(px(3.0)).bg(
                if record.cell.is_error {
                    p.alias_state_error_primary
                } else {
                    p.alias_state_business_primary
                },
            ));
        }
        if !is_request_only {
            let is_summary = record.collapsed_summary_kind.is_some();
            let summary_kind = record.collapsed_summary_kind;
            let record_click = record.clone();
            let record_key = record.clone();
            row = row
                .focusable()
                .tab_index(0)
                .focus_ring(cx)
                .hover(|row| row.bg(cx.theme().palette.alias_interactive_bg_hover))
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    if event.click_count() > 1 && this.toggle_from_double_click(&record_click, cx) {
                        cx.stop_propagation();
                        return;
                    }
                    if event.click_count() > 1 {
                        cx.stop_propagation();
                        return;
                    }
                    if let Some(kind) = summary_kind {
                        this.expand_summary(&record_click, kind, cx);
                    } else if is_summary {
                        return;
                    } else {
                        this.select_record(record_click.cell.index, true, cx);
                    }
                    cx.stop_propagation();
                }))
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    if !matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        return;
                    }
                    window.prevent_default();
                    if let Some(kind) = summary_kind {
                        this.expand_summary(&record_key, kind, cx);
                    } else {
                        this.select_record(record_key.cell.index, true, cx);
                    }
                    cx.stop_propagation();
                }));
        }
        row.into_any_element()
    }

    fn detail_header(
        &mut self,
        selected: Option<&TableRecord>,
        request: Option<&TrajectoryRequestNumber>,
        prompt_selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let t = self.translator;
        let mut title = div().flex().items_center().min_w_0().gap(px(8.0));
        if let Some(request) = request {
            let location = if request.purpose == super::model::RequestPurpose::Compaction {
                self.tp(
                    "request.compaction",
                    &[("section", &section_label(request.turn, t))],
                )
            } else {
                section_label(request.turn, t)
            };
            title =
                title
                    .child(
                        div()
                            .size(px(5.0))
                            .rounded_full()
                            .bg(p.alias_label_secondary),
                    )
                    .child(div().font_weight(FontWeight::MEDIUM).child(
                        self.tp("request.label", &[("request", &request.number.to_string())]),
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(p.alias_label_tertiary)
                            .child(location),
                    );
        } else if let Some(selected) = selected {
            let color = key_color(selected.cell.kind, cx);
            title = title
                .child(
                    div()
                        .flex_none()
                        .px(px(5.0))
                        .h(px(19.0))
                        .rounded(px(3.0))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color)
                        .child(t.text(kind_label_key(selected.cell.kind))),
                )
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_color(p.alias_label_tertiary)
                        .child(if prompt_selected {
                            selected.cell.text.clone()
                        } else if selected.cell.kind == TrajectoryCellKind::Compacted {
                            section_label(selected.turn, t)
                        } else {
                            format!("{} · {}", section_label(selected.turn, t), selected.group)
                        }),
                );
        }
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .h(px(42.0))
            .pl(px(12.0))
            .pr(px(8.0))
            .border_b(px(0.5))
            .border_color(p.alias_border_l2)
            .child(title)
            .child(
                div()
                    .id("trajectory-details-close")
                    .size(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .text_size(px(18.0))
                    .text_color(p.alias_label_secondary)
                    .hover(|el| {
                        el.bg(p.alias_interactive_bg_hover)
                            .text_color(p.alias_label_primary)
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.clear_inspector_selection(cx)))
                    .child("×"),
            )
            .into_any_element()
    }

    fn detail_tabs_row(&mut self, tabs: &[DetailTabItem], cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette;
        let t = self.translator;
        let mut row = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(34.0))
            .px(px(8.0))
            .gap(px(1.0))
            .border_b(px(0.5))
            .border_color(p.alias_border_l2)
            .overflow_hidden()
            .whitespace_nowrap();
        for tab in tabs {
            let id = tab.id;
            let active = self.active_tab == id;
            row = row.child(
                div()
                    .id(SharedString::from(format!(
                        "trajectory-detail-{}",
                        id.as_str()
                    )))
                    .relative()
                    .h_full()
                    .px(px(9.0))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(13.0))
                    .text_color(if active {
                        p.alias_state_business_primary
                    } else {
                        p.alias_label_tertiary
                    })
                    .hover(|el| {
                        el.bg(p.alias_interactive_bg_hover)
                            .text_color(p.alias_label_primary)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.activate_tab(id, cx)))
                    .child(t.text(tab.label_key))
                    .when(active, |el| {
                        el.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left(px(9.0))
                                .right(px(9.0))
                                .h(px(2.0))
                                .rounded_t(px(1.0))
                                .bg(p.alias_state_business_primary),
                        )
                    }),
            );
        }
        row.into_any_element()
    }

    fn request_records(&self, request: &TrajectoryRequestNumber) -> Vec<TableRecord> {
        let streaming = self.streaming_map();
        self.all_records()
            .iter()
            .filter(|record| record.turn == request.turn && record.group == request.group)
            .map(|record| self.current_record(record, &streaming))
            .collect()
    }

    fn hierarchy_links(
        &mut self,
        record: &TableRecord,
        parents: &ParentRecords,
        t: Translator,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = cx.theme().palette;
        let request_numbers = index_request_numbers(Some(&self.snapshot.request_numbers));
        let assistant_target = if record.cell.kind == TrajectoryCellKind::Message {
            request_numbers
                .get(&request_key(record.turn, &record.group))
                .and_then(|number| {
                    self.snapshot
                        .request_numbers
                        .iter()
                        .find(|request| request.number == *number)
                })
                .map(|request| (request.number, request_identity(request)))
        } else {
            None
        };
        let has_assistant_target = assistant_target.is_some();
        if !has_assistant_target && parents.message.is_none() && parents.tool.is_none() {
            return None;
        }
        let mut links = div().flex().flex_wrap().gap(px(5.0));
        if let Some((number, identity)) = assistant_target {
            links = links.child(
                div()
                    .id("trajectory-hierarchy-request")
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .px(px(5.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .text_color(p.alias_state_business_primary)
                    .hover(|link| link.bg(cx.theme().palette.alias_interactive_bg_hover))
                    .child(self.tp("request.label", &[("request", &number.to_string())]))
                    .child(icon("chevron-right-outline").size(11.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_request(identity.clone(), DetailTab::Overview, cx);
                        cx.stop_propagation();
                    })),
            );
        }
        if let Some(parent) = parents.message.clone() {
            links = links.child(
                div()
                    .id("trajectory-hierarchy-message")
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .px(px(5.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .text_color(p.alias_state_business_primary)
                    .hover(|link| link.bg(cx.theme().palette.alias_interactive_bg_hover))
                    .child(t.text("details.assistantMessage"))
                    .child(icon("chevron-right-outline").size(11.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_record_summary(&parent, cx);
                        cx.stop_propagation();
                    })),
            );
        }
        if let Some(parent) = parents.tool.clone() {
            links = links.child(
                div()
                    .id("trajectory-hierarchy-tool")
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .px(px(5.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .text_color(p.alias_state_business_primary)
                    .hover(|link| link.bg(cx.theme().palette.alias_interactive_bg_hover))
                    .child(t.text("details.toolCall"))
                    .child(icon("chevron-right-outline").size(11.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_record_summary(&parent, cx);
                        cx.stop_propagation();
                    })),
            );
        }
        Some(
            div()
                .flex()
                .px(px(12.0))
                .py(px(6.0))
                .gap(px(8.0))
                .border_b(px(0.5))
                .border_color(p.alias_border_l2)
                .child(
                    div()
                        .flex_none()
                        .w(px(86.0))
                        .text_size(px(11.0))
                        .text_color(p.alias_label_tertiary)
                        .child(t.text(if has_assistant_target {
                            "details.source"
                        } else {
                            "details.hierarchy"
                        })),
                )
                .child(links)
                .into_any_element(),
        )
    }

    fn detail_content(
        &mut self,
        selected: Option<TableRecord>,
        request: Option<TrajectoryRequestNumber>,
        prompt_selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.translator;
        if let Some(request) = request {
            let records = self.request_records(&request);
            let assistant = records
                .iter()
                .find(|record| {
                    record.cell.kind == TrajectoryCellKind::Message && !record.cell.request_only
                })
                .cloned();
            let anchor = assistant.clone().or_else(|| records.first().cloned());
            let state = request.status.unwrap_or_else(|| {
                if assistant
                    .as_ref()
                    .and_then(|record| record.cell.assistant_metrics.as_ref())
                    .is_some_and(|metrics| metrics.completed_time.is_none())
                    || (assistant.is_none()
                        && records
                            .iter()
                            .any(|record| state_of(record) == RecordState::Running))
                {
                    RecordState::Running
                } else {
                    RecordState::Complete
                }
            });
            match self.active_tab {
                DetailTab::Options => {
                    return request.request_config.as_ref().map_or_else(
                        || no_payload(t.text("options.notRecorded"), cx),
                        |options| json_tree_facade(options, false, cx),
                    );
                }
                DetailTab::Usage => {
                    let usage = request.usage.clone().or_else(|| {
                        assistant
                            .as_ref()
                            .and_then(|record| usage_from_assistant(&record.cell))
                    });
                    let cumulative = request.cumulative_usage.clone().or(usage.clone());
                    let mut out = div().flex().flex_col();
                    out = out.child(section_header(t.text("usage.thisRequest"), cx));
                    out = out.child(usage_rows(usage.as_ref(), t, cx));
                    out = out.child(section_header(t.text("usage.sessionCumulative"), cx));
                    out = out.child(usage_rows(cumulative.as_ref(), t, cx));
                    return out.into_any_element();
                }
                DetailTab::Timing => {
                    return fact_rows(
                        request_timing_rows(
                            assistant.as_ref(),
                            anchor.as_ref(),
                            Some(&request),
                            false,
                            t,
                        ),
                        cx,
                    );
                }
                _ => {
                    let tool_calls = records
                        .iter()
                        .filter(|record| record.cell.kind == TrajectoryCellKind::Tool)
                        .count();
                    let subtool_calls = records
                        .iter()
                        .filter(|record| record.cell.kind == TrajectoryCellKind::Subtool)
                        .count();
                    let mut rows = vec![(
                        t.text("details.status"),
                        status_label(state, t),
                        state == RecordState::Error,
                    )];
                    if request.purpose == super::model::RequestPurpose::Compaction {
                        rows.push((
                            t.text("details.purpose"),
                            t.text("request.compactionPurpose"),
                            false,
                        ));
                    }
                    if let Some(provider) = request.provider.clone().or_else(|| {
                        request
                            .request_config
                            .as_ref()
                            .and_then(|config| config.get("provider"))
                            .and_then(JsonValue::as_str)
                            .map(str::to_string)
                    }) {
                        rows.push((t.text("details.provider"), provider, false));
                    }
                    if let Some(model_name) = request.model.clone().or_else(|| {
                        request
                            .request_config
                            .as_ref()
                            .and_then(|config| config.get("model"))
                            .and_then(JsonValue::as_str)
                            .map(str::to_string)
                    }) {
                        rows.push((t.text("details.model"), model_name, false));
                    }
                    rows.push((t.text("details.toolCalls"), tool_calls.to_string(), false));
                    if subtool_calls > 0 {
                        rows.push((
                            t.text("details.subtoolCalls"),
                            subtool_calls.to_string(),
                            false,
                        ));
                    }
                    if let Some(error) = request_error_message(&request, t) {
                        rows.push((
                            t.text(if state != RecordState::Error && request.retry.is_some() {
                                "details.lastAttemptError"
                            } else {
                                "details.error"
                            }),
                            error,
                            state == RecordState::Error,
                        ));
                    }
                    if let Some(retry) = request.retry {
                        rows.push((
                            t.text("details.retry"),
                            request.max_retries.map_or_else(
                                || retry.to_string(),
                                |maximum| {
                                    self.tp(
                                        "request.retryProgress",
                                        &[
                                            ("retry", &retry.to_string()),
                                            ("maximum", &maximum.to_string()),
                                        ],
                                    )
                                },
                            ),
                            false,
                        ));
                    }
                    if let Some(delay) = request.retry_delay_ms {
                        rows.push((
                            t.text("details.retryDelay"),
                            format_duration_ms(delay, t),
                            false,
                        ));
                    }
                    let mut out = div().flex().flex_col().child(fact_rows(rows, cx));
                    if request.request_config.is_some() {
                        out = out.child(section_header(t.text("tab.options"), cx));
                        out = out.child(json_tree_facade(
                            request.request_config.as_ref().unwrap(),
                            true,
                            cx,
                        ));
                    }
                    let usage = request.usage.clone().or_else(|| {
                        assistant
                            .as_ref()
                            .and_then(|record| usage_from_assistant(&record.cell))
                    });
                    out = out.child(section_header(t.text("tab.usage"), cx));
                    out = out.child(usage_rows(usage.as_ref(), t, cx));
                    out = out.child(section_header(t.text("tab.timing"), cx));
                    out = out.child(fact_rows(
                        request_timing_rows(
                            assistant.as_ref(),
                            anchor.as_ref(),
                            Some(&request),
                            true,
                            t,
                        ),
                        cx,
                    ));
                    return out.into_any_element();
                }
            }
        }
        let Some(record) = selected else {
            return div().into_any_element();
        };
        if prompt_selected {
            let (system, _tools) = system_prompt_parts(record.cell.prompt_detail.as_ref());
            let system = system.or(record.cell.system_prompt_detail.clone());
            match self.active_tab {
                DetailTab::Diff => {
                    if let (Some(before), Some(after)) = (
                        record.cell.previous_prompt_detail.as_ref(),
                        record.cell.prompt_detail.as_ref(),
                    ) {
                        return prompt_diff_element(before, after, t, cx);
                    }
                }
                DetailTab::SystemPrompt => {
                    return system.as_deref().map_or_else(
                        || no_payload(t.text("record.systemPromptMissing"), cx),
                        |system| markdown_element(system, false, cx),
                    );
                }
                DetailTab::Tools => {
                    return if record.cell.prompt_detail.is_some() {
                        self.tool_catalog(record.cell.prompt_detail.as_ref(), &record, t, cx)
                    } else {
                        no_payload(t.text("record.toolsUnavailable"), cx)
                    };
                }
                _ => {}
            }
        }
        match self.active_tab {
            DetailTab::Rendered => self.markdown_record_content(&record, true, false, t, cx),
            DetailTab::Raw => self.markdown_record_content(&record, false, false, t, cx),
            DetailTab::Source => record.cell.message_source.as_ref().map_or_else(
                || no_payload(t.text("source.notRecorded"), cx),
                |source| json_tree_facade(source, false, cx),
            ),
            DetailTab::Input => {
                if code_program(&record.cell).is_some() {
                    self.program_input(&record, false, t, cx)
                } else {
                    record_payload(&record, "input", false, t, cx)
                }
            }
            DetailTab::Output => {
                if matches!(
                    record.cell.kind,
                    TrajectoryCellKind::Tool | TrajectoryCellKind::Subtool
                ) {
                    let mut out = div().flex().flex_col();
                    out = out.child(section_header(t.text("record.rawResult"), cx));
                    if let Some(seq) = record.cell.result_seq {
                        if let Some(value) = self.snapshot.live_results.get(&seq) {
                            out = out.child(json_tree_facade(value, false, cx));
                        } else {
                            out = out.child(no_payload(
                                if state_of(&record) == RecordState::Running {
                                    t.text("code.running")
                                } else {
                                    t.text("record.rawResultUnavailable")
                                },
                                cx,
                            ));
                        }
                    } else {
                        out = out.child(no_payload(t.text("record.rawResultUnavailable"), cx));
                    }
                    out = out.child(section_header(t.text("record.renderedResult"), cx));
                    out = out.child(if code_program(&record.cell).is_some() {
                        program_output(&record, t, cx)
                    } else {
                        record_payload(&record, "output", false, t, cx)
                    });
                    out.into_any_element()
                } else {
                    record_payload(&record, "output", false, t, cx)
                }
            }
            DetailTab::Schema => record_schema(&record, false, t, cx),
            DetailTab::Timing => fact_rows(timing_rows(&record, false, t), cx),
            _ => {
                let state = state_of(&record);
                if record.cell.kind == TrajectoryCellKind::Compacted {
                    let mut rows = vec![
                        (
                            t.text("details.status"),
                            status_label(state, t),
                            state == RecordState::Error,
                        ),
                        (
                            t.text("timing.duration"),
                            format_elapsed_seconds(record.cell.time_seconds, &t),
                            false,
                        ),
                        (t.text("usage.tokens"), "—".to_string(), false),
                    ];
                    let mut out = div()
                        .flex()
                        .flex_col()
                        .child(fact_rows(std::mem::take(&mut rows), cx));
                    if record.cell.output_detail.is_some() {
                        out = out.child(self.markdown_record_content(&record, true, false, t, cx));
                    }
                    return out.into_any_element();
                }
                let mut rows = Vec::new();
                let parents: ParentRecords = parent_records(&self.all_records(), &record);
                if let Some(source) = &record.cell.message_source {
                    rows.push((
                        t.text("details.source"),
                        message_source_label(source, t),
                        false,
                    ));
                }
                rows.push((
                    t.text("details.status"),
                    status_label(state, t),
                    state == RecordState::Error,
                ));
                if record.cell.kind == TrajectoryCellKind::Message {
                    rows.extend(token_rows(&record.cell, t));
                }
                if matches!(
                    record.cell.kind,
                    TrajectoryCellKind::User | TrajectoryCellKind::Context
                ) {
                    rows.push((
                        t.text("timing.duration"),
                        format_elapsed_seconds(record.cell.time_seconds, &t),
                        false,
                    ));
                }
                if parents.message.is_some() {
                    rows.push((
                        t.text("details.hierarchy"),
                        t.text("details.assistantMessage"),
                        false,
                    ));
                }
                if parents.tool.is_some() {
                    rows.push((
                        t.text("details.hierarchy"),
                        t.text("details.toolCall"),
                        false,
                    ));
                }
                let hierarchy = self.hierarchy_links(&record, &parents, t, cx);
                let mut out = div().flex().flex_col();
                if let Some(hierarchy) = hierarchy {
                    out = out.child(hierarchy);
                }
                out = out.child(fact_rows(rows, cx));
                if let Some(program) = code_program(&record.cell) {
                    if !program.description.is_empty() {
                        out = out.child(
                            div()
                                .px(px(12.0))
                                .py(px(8.0))
                                .text_color(cx.theme().palette.alias_label_secondary)
                                .child(program.description),
                        );
                    }
                    out = out.child(self.program_input(&record, true, t, cx));
                    let mut output_header = div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pr(px(8.0))
                        .child(section_header(t.text("code.output"), cx));
                    if let Some(output_copy) = record.cell.output_detail.clone() {
                        output_header = output_header.child(self.copy_button(
                            "program-output",
                            output_copy,
                            t.text("code.copyOutput"),
                            cx,
                        ));
                    }
                    out = out.child(output_header);
                    out = out.child(program_output(&record, t, cx));
                } else if is_markdown_record(&record) {
                    out = out.child(section_header(t.text("tab.preview"), cx));
                    out = out.child(self.markdown_record_content(&record, true, true, t, cx));
                } else {
                    if record.cell.input_detail.is_some() {
                        out = out.child(section_header(t.text("tab.payload"), cx));
                        out = out.child(record_payload(&record, "input", true, t, cx));
                    }
                    if record.cell.output_detail.is_some() {
                        out = out.child(section_header(t.text("tab.result"), cx));
                        out = out.child(record_payload(&record, "output", true, t, cx));
                    }
                    out = out.child(section_header(t.text("tab.schema"), cx));
                    out = out.child(record_schema(&record, true, t, cx));
                }
                out.into_any_element()
            }
        }
    }
}

impl Render for TrajectoryTable {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        if !self.scroll_initialized && !self.snapshot.history_loading {
            self.scroll_initialized = true;
            self.follows_tail = true;
            self.table_scroll.scroll_to_bottom();
        } else if self.follows_tail {
            self.table_scroll.scroll_to_bottom();
        }
        self.apply_pending_scroll();
        let all_records = self.all_records();
        let records = self.projected_records();
        let streaming = self.streaming_map();
        let request_groups = self.request_groups();
        let request_boundaries = index_request_boundaries(&all_records, &request_groups);
        let request_numbers = index_request_numbers(Some(&self.snapshot.request_numbers));
        let request_runs = index_request_boundary_runs(&records, &request_groups);
        let selected = self.selected_record();
        let selected_request_info = self.selected_request_info();
        let active_turn = selected_request_info
            .as_ref()
            .and_then(|request| request.turn)
            .or_else(|| selected.as_ref().and_then(|record| record.turn));
        let active_section = if selected_request_info.is_some() {
            selected_request_info.as_ref().and_then(|request| {
                self.request_records(request)
                    .first()
                    .map(|record| record.section)
            })
        } else {
            selected.as_ref().map(|record| record.section)
        };

        let virtualization_enabled =
            self.snapshot.has_older_records || records.len() > VIRTUALIZATION_THRESHOLD;
        let virtualizable: Vec<_> = records.iter().map(TableRecord::virtualizable).collect();
        let virtual_rows = group_trajectory_virtual_rows(virtualizable);
        let viewport = f32::from(self.table_scroll.bounds().size.height).max(1.0);
        let scroll_top = -f32::from(self.table_scroll.offset().y);
        let mut row_entries: Vec<(TableRecord, usize, bool)> = Vec::new();
        if virtualization_enabled {
            let mut offsets = Vec::with_capacity(virtual_rows.len() + 1);
            let mut acc = 0.0f32;
            offsets.push(0.0);
            for row in &virtual_rows {
                acc += row.height as f32;
                offsets.push(acc);
            }
            let overscan_px = VIRTUAL_OVERSCAN_ROWS as f32 * 30.0;
            let scroll_margin = if self.snapshot.has_older_records {
                HISTORY_LOAD_ROW_HEIGHT_PX
            } else {
                0.0
            };
            let virtual_scroll_top = (scroll_top - scroll_margin).max(0.0);
            let start_y = (virtual_scroll_top - overscan_px).max(0.0);
            let end_y = virtual_scroll_top + viewport + overscan_px;
            let start = offsets
                .partition_point(|offset| *offset < start_y)
                .saturating_sub(1);
            let end = offsets
                .partition_point(|offset| *offset <= end_y)
                .min(virtual_rows.len());
            if start > 0 {
                row_entries.push((
                    TableRecord {
                        turn: None,
                        section: usize::MAX,
                        group: String::new(),
                        group_start: false,
                        turn_start: false,
                        cell: TrajectoryCellProps::new(
                            0,
                            TrajectoryCellKind::System,
                            String::new(),
                        ),
                        turn_end: false,
                        collapsed_summary: Some(format!("__spacer_top_{}", offsets[start])),
                        collapsed_summary_kind: None,
                    },
                    0,
                    false,
                ));
            }
            for row in &virtual_rows[start..end] {
                for (entry_index, entry) in row.entries.iter().enumerate() {
                    let terminal = entry.record.cell.request_only
                        && row
                            .entries
                            .last()
                            .is_some_and(|last| last.record.cell.request_only)
                        && entry_index + 1 == row.entries.len();
                    let Some(original) = records.get(entry.logical_index) else {
                        continue;
                    };
                    row_entries.push((
                        self.current_record(original, &streaming),
                        entry.logical_index,
                        terminal,
                    ));
                }
            }
            let total = offsets.last().copied().unwrap_or(0.0);
            let bottom = (total - offsets[end]).max(0.0);
            if bottom > 0.0 {
                row_entries.push((
                    TableRecord {
                        turn: None,
                        section: usize::MAX - 1,
                        group: String::new(),
                        group_start: false,
                        turn_start: false,
                        cell: TrajectoryCellProps::new(
                            0,
                            TrajectoryCellKind::System,
                            String::new(),
                        ),
                        turn_end: false,
                        collapsed_summary: Some(format!("__spacer_bottom_{bottom}")),
                        collapsed_summary_kind: None,
                    },
                    0,
                    false,
                ));
            }
        } else {
            let len = records.len();
            row_entries = records
                .iter()
                .enumerate()
                .map(|(position, record)| {
                    (
                        self.current_record(record, &streaming),
                        position,
                        record.cell.request_only && position + 1 == len,
                    )
                })
                .collect();
        }

        let mut ledger = div().flex().flex_col().w_full();
        if self.snapshot.history_loading || !self.scroll_initialized {
            ledger = ledger.child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .h(px(30.0))
                    .border_b(px(0.5))
                    .border_color(p.alias_border_l2)
                    .text_size(px(12.0))
                    .text_color(p.alias_label_secondary)
                    .child(state_dot(RecordState::Running, cx))
                    .child(self.t("history.loadingTrajectory")),
            );
        }
        if self.snapshot.has_older_records {
            let busy = self.snapshot.older_history_loading || self.older_requested;
            ledger = ledger.child(
                div()
                    .id("trajectory-load-older")
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .h(px(29.0))
                    .cursor_pointer()
                    .border_b(px(0.5))
                    .border_color(p.alias_border_l1)
                    .text_size(px(12.0))
                    .text_color(p.alias_label_secondary)
                    .hover(|el| {
                        el.bg(p.alias_interactive_bg_hover)
                            .text_color(p.alias_label_primary)
                    })
                    .when(busy, |el| el.opacity(0.65).cursor_default())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.older_requested {
                            this.older_requested = true;
                            cx.emit(TrajectoryTableEvent::LoadOlder);
                        }
                    }))
                    .when(busy, |el| el.child(state_dot(RecordState::Running, cx)))
                    .child(if busy {
                        self.t("history.loadingEarlier")
                    } else {
                        self.t("history.loadEarlier")
                    }),
            );
        }
        let timeline_focus_indexes = self.snapshot.timeline_focus_indexes.clone();
        for (record, position, terminal) in row_entries {
            if record.section == usize::MAX || record.section == usize::MAX - 1 {
                if let Some(height_text) = &record.collapsed_summary {
                    let prefix = if record.section == usize::MAX {
                        "__spacer_top_"
                    } else {
                        "__spacer_bottom_"
                    };
                    let height = height_text
                        .strip_prefix(prefix)
                        .and_then(|value| value.parse::<f32>().ok())
                        .unwrap_or(0.0);
                    ledger = ledger.child(div().h(px(height)).flex_none());
                }
                continue;
            }
            ledger = ledger.child(self.row(
                record,
                position,
                terminal,
                active_turn,
                active_section,
                &request_boundaries,
                &request_numbers,
                &request_runs,
                timeline_focus_indexes.as_ref(),
                cx,
            ));
        }

        let scroller = div()
            .id("trajectory-table-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.table_scroll)
            .on_scroll_wheel(cx.listener(|this, _, _, cx| {
                this.apply_scroll_tail_state(cx);
                cx.notify();
            }))
            .on_click(cx.listener(|this, _, _, cx| this.clear_all_selections(cx)))
            .child(ledger);

        let mut root = div()
            .id("trajectory-table")
            .relative()
            .flex()
            .flex_1()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .bg(p.alias_bg_layer_1)
            .text_color(p.alias_label_primary)
            .track_focus(&self.focus_handle)
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.details_drag = None;
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if !event.dragging() {
                    this.details_drag = None;
                    return;
                }
                if let Some(drag) = this.details_drag {
                    let next = clamp_details_width(
                        drag.start_width + drag.start_x - f32::from(event.position.x),
                        drag.split_width,
                    );
                    this.details_width = Some(next);
                    this.tool_request_offset = Some(
                        drag.start_tool_request_offset
                            + (next - drag.start_width) * super::model::TOOL_REQUEST_SHARE,
                    );
                    cx.notify();
                }
            }))
            .child(scroller);

        let prompt_selected = selected.as_ref().is_some_and(|record| {
            record.cell.kind == TrajectoryCellKind::System
                && (record.cell.prompt_detail.is_some()
                    || record.cell.system_prompt_detail.is_some())
        });
        if selected_request_info.is_some() || prompt_selected || selected.is_some() {
            let viewport_width = f32::from(window.viewport_size().width);
            let width = self
                .details_width
                .unwrap_or_else(|| (viewport_width * 0.38).clamp(320.0, 440.0))
                .clamp(320.0, 720.0);
            let tabs: Vec<DetailTabItem> = if let Some(request) = &selected_request_info {
                REQUEST_TABS
                    .iter()
                    .copied()
                    .filter(|tab| tab.id != DetailTab::Options || request.request_config.is_some())
                    .collect()
            } else {
                selected.as_ref().map(detail_tabs).unwrap_or_default()
            };
            let content = self.detail_content(
                selected.clone(),
                selected_request_info.clone(),
                prompt_selected,
                cx,
            );
            let split_width = viewport_width;
            let current_offset = self.tool_request_offset.unwrap_or_else(|| {
                split_width * super::model::TOOL_REQUEST_SHARE
                    - default_tool_request_width(split_width)
            });
            let details = div()
                .relative()
                .flex()
                .flex_none()
                .flex_col()
                .w(px(width))
                .max_w(px((viewport_width - 280.0).max(320.0)))
                .min_h_0()
                .border_l(px(0.5))
                .border_color(p.alias_border_l2)
                .bg(p.alias_bg_layer_1)
                .child(
                    div()
                        .id("trajectory-details-resize")
                        .absolute()
                        .left(px(-4.0))
                        .top_0()
                        .bottom_0()
                        .w(px(8.0))
                        .cursor(CursorStyle::ResizeLeftRight)
                        .tab_index(0)
                        .focus_ring(cx)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                this.details_drag = Some(DetailsResizeDrag {
                                    start_x: f32::from(event.position.x),
                                    start_width: width,
                                    split_width,
                                    start_tool_request_offset: current_offset,
                                });
                                cx.stop_propagation();
                            }),
                        )
                        .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                            if event.click_count() == 2 {
                                this.details_width = None;
                                this.tool_request_offset = None;
                                cx.notify();
                            }
                        }))
                        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                            let direction = match event.keystroke.key.as_str() {
                                "left" => 1.0,
                                "right" => -1.0,
                                _ => return,
                            };
                            let current = this.details_width.unwrap_or(width);
                            let next = clamp_details_width(
                                current + direction * DETAILS_RESIZE_STEP,
                                split_width,
                            );
                            this.details_width = Some(next);
                            this.tool_request_offset = Some(
                                current_offset
                                    + (next - current) * super::model::TOOL_REQUEST_SHARE,
                            );
                            window.prevent_default();
                            cx.notify();
                        })),
                )
                .child(self.detail_header(
                    selected.as_ref(),
                    selected_request_info.as_ref(),
                    prompt_selected,
                    cx,
                ))
                .child(self.detail_tabs_row(&tabs, cx))
                .child(
                    div()
                        .id("trajectory-detail-panel")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.detail_scroll)
                        .child(content),
                );
            root = root.child(details);
        }
        root
    }
}
