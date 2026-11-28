//! Native GPUI Statistics tab.
//!
//! This is the render adapter for the platform-neutral row model in
//! [`super::table`]. It follows `StatsView.tsx`: the table owns viewport
//! scrolling, the first mount anchors at the newest turn, reaching the top
//! requests an older page, running rows refresh once per second, turn rows
//! expand/collapse, and the footer owns totals/event/delta/context controls.

use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, ClipboardItem, Context, IntoElement, KeyDownEvent, ObjectFit, ParentElement,
    Render, ScrollHandle, SharedString, Styled, Timer, Window, div, img, prelude::*, px, relative,
    rgb,
};

use crate::units::u055c::COLUMN_WIDTHS_PERCENT;

use super::aggregate::{
    ContextMode, SessionStatsProjectionLike, TokenUsageProjectionLike, aggregate_totals,
    totals_from_projections, turn_context,
};
use super::contract::{ImageAttachmentRef, LoadOlderResult, StatsSnapshot};
use super::locale::translate;
use super::table::{
    COPY_FEEDBACK_MS, CallBodyModel, CopyStatus, IMAGE_PREVIEW_DELAY_MS, ImagePreviewState,
    LOAD_OLDER_THRESHOLD, LightboxImage, RowKind, StatsRowModel, StepControlAction,
    StepDetailModel, StepListMode, StepViewState, TimeBreakdown, TimeValues, ViewMode, ViewState,
    cap_code_lines, create_view_state, default_turn_open, empty_step_view, is_time_running,
    tone_index, total_span, totals_row_model, turn_row_models,
};
use super::usage::is_number;

const BG_LAYER_1: u32 = 0x232324;
const BG_LAYER_2: u32 = 0x2c2c2e;
const BORDER_L1: u32 = 0x303031;
const BORDER_L2: u32 = 0x3d3d3e;
const LABEL_PRIMARY: u32 = 0xf9fafb;
const LABEL_SECONDARY: u32 = 0xcfd3d6;
const LABEL_TERTIARY: u32 = 0xadb2b8;
const BUSINESS_PRIMARY: u32 = 0x7aaaff;
const TOOL_ORANGE: u32 = 0xf59e0b;
const TTFT_BLUE: u32 = 0x7aaaff;
const GRAY_REST: u32 = 0x81838c;

struct StatsTooltip(SharedString);

impl Render for StatsTooltip {
    fn render(&mut self, _: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded_md()
            .max_w(px(420.))
            .bg(rgb(0x24272d))
            .text_color(rgb(LABEL_PRIMARY))
            .text_size(px(12.))
            .whitespace_normal()
            .child(self.0.clone())
    }
}

/// Asynchronous paging state mirrored from `StatsView.tsx`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OlderPageStatus {
    #[default]
    Ready,
    Loading,
    Exhausted,
    Failed,
}

/// Scroll metrics captured before an older page request commits.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PendingPrepend {
    pub height: f32,
    pub top: f32,
    pub first_turn: Option<f64>,
}

/// Native Statistics tab state and GPUI entity.
pub struct StatsView {
    snapshot: StatsSnapshot,
    view: ViewState,
    now: f64,
    page_status: OlderPageStatus,
    visible_turns: BTreeSet<i64>,
    scroll: ScrollHandle,
    initialized: bool,
    auto_loaded: bool,
    pending_prepend: Option<PendingPrepend>,
    requested_older: bool,
    copy_states: std::collections::BTreeMap<String, CopyStatus>,
    copy_epochs: std::collections::BTreeMap<String, u64>,
    image_preview_epoch: u64,
    projection_stats: Option<SessionStatsProjectionLike>,
    projection_usage: Option<TokenUsageProjectionLike>,
    image_urls: std::collections::BTreeMap<String, String>,
    image_failures: std::collections::BTreeSet<String>,
    image_loading: std::collections::BTreeSet<String>,
    image_loader: Option<Rc<dyn Fn(ImageAttachmentRef)>>,
    older_loader: Option<Rc<dyn Fn()>>,
    image_previews: std::collections::BTreeMap<i64, ImagePreviewState>,
    lightbox: Option<LightboxImage>,
}

impl StatsView {
    /// Create the tab with the newest-turn-open default.
    pub fn new(snapshot: StatsSnapshot) -> Self {
        Self {
            snapshot,
            view: create_view_state(),
            now: dsh_prelude::chrono::Local::now().timestamp_millis() as f64,
            page_status: OlderPageStatus::Ready,
            visible_turns: BTreeSet::new(),
            scroll: ScrollHandle::new(),
            initialized: false,
            auto_loaded: false,
            pending_prepend: None,
            requested_older: false,
            copy_states: std::collections::BTreeMap::new(),
            copy_epochs: std::collections::BTreeMap::new(),
            image_preview_epoch: 0,
            projection_stats: None,
            projection_usage: None,
            image_urls: std::collections::BTreeMap::new(),
            image_failures: std::collections::BTreeSet::new(),
            image_loading: std::collections::BTreeSet::new(),
            image_loader: None,
            older_loader: None,
            image_previews: std::collections::BTreeMap::new(),
            lightbox: None,
        }
    }

    /// Attach the injected Conversation image-cache loader. The callback owns
    /// the asynchronous object-URL/cache lifetime and reports back through
    /// [`Self::set_image_result`].
    pub fn set_image_loader(&mut self, loader: Rc<dyn Fn(ImageAttachmentRef)>) {
        self.image_loader = Some(loader);
    }

    /// Attach the injected older-page loader. It is invoked synchronously when
    /// the scroll/button gesture commits; the async owner reports the outcome
    /// through [`Self::finish_load_older`].
    pub fn set_older_loader(&mut self, loader: Rc<dyn Fn()>) {
        self.older_loader = Some(loader);
    }

    /// Replace the published snapshot. Reference equality is intentionally not
    /// required in Rust: every snapshot commit notifies one GPUI entity.
    pub fn update_snapshot(&mut self, snapshot: StatsSnapshot, cx: &mut Context<Self>) {
        let old_first = self.snapshot.turns.first().map(|turn| turn.turn);
        let new_first = snapshot.turns.first().map(|turn| turn.turn);
        if self.page_status == OlderPageStatus::Loading && old_first != new_first {
            self.page_status = OlderPageStatus::Ready;
        }
        self.snapshot = snapshot;
        cx.notify();
    }

    /// Publish the host projections used for the whole-session totals row.
    pub fn update_projections(
        &mut self,
        stats: Option<SessionStatsProjectionLike>,
        usage: Option<TokenUsageProjectionLike>,
        cx: &mut Context<Self>,
    ) {
        self.projection_stats = stats;
        self.projection_usage = usage;
        cx.notify();
    }

    /// Current render clock. Host integration supplies `Date.now()` semantics.
    pub fn set_now(&mut self, now: f64, cx: &mut Context<Self>) {
        self.now = now;
        cx.notify();
    }

    /// Whether any visible metric continues to accrue time.
    pub fn has_running(&self) -> bool {
        self.snapshot.turns.iter().any(|turn| {
            is_time_running(&TimeValues::from(turn))
                || turn
                    .steps
                    .iter()
                    .any(|step| is_time_running(&TimeValues::from(step)))
        })
    }

    /// Advance running rows to the current wall-clock time. The host calls this
    /// from a one-second timer only while `has_running()` is true, matching the
    /// source effect without keeping a detached timer owner inside the view.
    pub fn tick_running(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.has_running() {
            return false;
        }
        self.now = dsh_prelude::chrono::Local::now().timestamp_millis() as f64;
        cx.notify();
        true
    }

    /// Record one row intersection, the native counterpart of the source
    /// IntersectionObserver; visible-only scaling keeps offscreen outliers from
    /// flattening the visible comparison.
    pub fn set_turn_visible(&mut self, turn: f64, visible: bool) -> bool {
        let key = turn as i64;
        let changed = if visible {
            self.visible_turns.insert(key)
        } else {
            self.visible_turns.remove(&key)
        };
        changed
    }

    /// Replace all visible turn keys after a viewport scan.
    pub fn set_visible_turns(&mut self, turns: impl IntoIterator<Item = f64>) {
        self.visible_turns = turns.into_iter().map(|turn| turn as i64).collect();
    }

    fn latest_turn(&self) -> Option<f64> {
        self.snapshot.turns.last().map(|turn| turn.turn)
    }

    /// Open state of one turn after explicit state and view mode defaults.
    pub fn is_turn_open(&self, turn_number: f64) -> bool {
        self.view
            .open_turns
            .get(&(turn_number as i64))
            .copied()
            .unwrap_or_else(|| default_turn_open(self.view.mode, turn_number, self.latest_turn()))
    }

    /// True when every turn is open.
    pub fn all_open(&self) -> bool {
        !self.snapshot.turns.is_empty()
            && self
                .snapshot
                .turns
                .iter()
                .all(|turn| self.is_turn_open(turn.turn))
    }

    /// Toggle one turn row.
    pub fn toggle_turn(&mut self, turn_number: f64, cx: &mut Context<Self>) {
        let open = self.is_turn_open(turn_number);
        self.view.open_turns.insert(turn_number as i64, !open);
        cx.notify();
    }

    /// Expand all rows, or collapse all rows when already all-open.
    pub fn toggle_all_turns(&mut self, cx: &mut Context<Self>) {
        let mode = if self.all_open() {
            ViewMode::None
        } else {
            ViewMode::All
        };
        self.view.mode = mode;
        self.view.open_turns.clear();
        cx.notify();
    }

    fn step_view(&self, turn_number: f64) -> StepViewState {
        self.view
            .step_views
            .get(&(turn_number as i64))
            .cloned()
            .unwrap_or_else(empty_step_view)
    }

    /// Toggle one step's detail accordion.
    pub fn toggle_step_detail(
        &mut self,
        turn_number: f64,
        step_number: f64,
        cx: &mut Context<Self>,
    ) {
        let mut state = self.step_view(turn_number);
        let key = step_number as i64;
        let open = state.open.get(&key).copied().unwrap_or(false);
        state.open.insert(key, !open);
        self.view.step_views.insert(turn_number as i64, state);
        cx.notify();
    }

    /// Toggle monospace wrapping in one step detail.
    pub fn toggle_detail_wrap(&mut self, turn_number: f64, cx: &mut Context<Self>) {
        let mut state = self.step_view(turn_number);
        state.wrap = Some(!state.wrap.unwrap_or(false));
        self.view.step_views.insert(turn_number as i64, state);
        cx.notify();
    }

    /// Toggle raw arguments of one call.
    pub fn toggle_call_raw(&mut self, turn_number: f64, call_id: String, cx: &mut Context<Self>) {
        let mut state = self.step_view(turn_number);
        let next = !state.raw.get(&call_id).copied().unwrap_or(false);
        state.raw.insert(call_id, next);
        self.view.step_views.insert(turn_number as i64, state);
        cx.notify();
    }

    /// Publish the outcome of the injected Conversation image cache lookup.
    pub fn set_image_result(
        &mut self,
        attachment_id: String,
        result: Result<String, ()>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(url) => {
                self.image_loading.remove(&attachment_id);
                self.image_failures.remove(&attachment_id);
                self.image_urls.insert(attachment_id, url);
            }
            Err(()) => {
                self.image_loading.remove(&attachment_id);
                self.image_urls.remove(&attachment_id);
                self.image_failures.insert(attachment_id);
            }
        }
        cx.notify();
    }

    /// Open or close the delayed hover preview of one turn's prompt images.
    pub fn set_image_preview_open(&mut self, turn: f64, open: bool, cx: &mut Context<Self>) {
        self.image_preview_epoch = self.image_preview_epoch.wrapping_add(1);
        let epoch = self.image_preview_epoch;
        let state = self.image_previews.entry(turn as i64).or_default();
        if open {
            state.hover_open();
            if let Some(loader) = self.image_loader.clone() {
                if let Some(turn_metrics) = self
                    .snapshot
                    .turns
                    .iter()
                    .find(|candidate| candidate.turn == turn)
                {
                    for attachment in &turn_metrics.prompt_images {
                        self.image_loading.insert(attachment.attachment_id.clone());
                        loader(attachment.clone());
                    }
                }
            }
            cx.spawn(async move |view, cx| {
                Timer::after(Duration::from_millis(IMAGE_PREVIEW_DELAY_MS)).await;
                let _ = view.update(cx, |this, cx| {
                    if this.image_preview_epoch == epoch {
                        if let Some(state) = this.image_previews.get_mut(&(turn as i64)) {
                            state.open = true;
                        }
                        cx.notify();
                    }
                });
            })
            .detach();
        } else {
            state.close_preview();
        }
        cx.notify();
    }

    /// Open the first prompt image full size when its cached URL is present.
    pub fn open_prompt_image(
        &mut self,
        turn: f64,
        attachment: &ImageAttachmentRef,
        cx: &mut Context<Self>,
    ) {
        let count = self
            .snapshot
            .turns
            .iter()
            .find(|candidate| candidate.turn == turn)
            .map(|candidate| candidate.prompt_images.len())
            .unwrap_or(1);
        if let Some(src) = self.image_urls.get(&attachment.attachment_id) {
            self.lightbox = Some(LightboxImage {
                src: src.clone(),
                alt: super::table::image_name(attachment, 1, count),
            });
        } else {
            self.image_loading.insert(attachment.attachment_id.clone());
            if let Some(loader) = self.image_loader.clone() {
                loader(attachment.clone());
            } else {
                self.image_failures.insert(attachment.attachment_id.clone());
            }
        }
        cx.notify();
    }

    /// Close the full image dialog.
    pub fn close_lightbox(&mut self, cx: &mut Context<Self>) {
        self.lightbox = None;
        cx.notify();
    }

    /// Copy exactly the displayed call body through GPUI's native clipboard.
    pub fn copy_detail_text(&mut self, key: String, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copy_states.insert(key.clone(), CopyStatus::Copied);
        let epoch = self
            .copy_epochs
            .get(&key)
            .copied()
            .unwrap_or(0)
            .wrapping_add(1);
        self.copy_epochs.insert(key.clone(), epoch);
        cx.spawn(async move |view, cx| {
            Timer::after(Duration::from_millis(COPY_FEEDBACK_MS)).await;
            let _ = view.update(cx, |this, cx| {
                if this.copy_epochs.get(&key).copied() == Some(epoch) {
                    this.copy_states.remove(&key);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Reset copy feedback after the host's COPY_FEEDBACK_MS timer settles.
    pub fn reset_copy_feedback(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.copy_states.remove(key).is_some() {
            cx.notify();
        }
    }

    /// Apply one exact step-control action from the controls row.
    pub fn apply_step_control(
        &mut self,
        turn_number: f64,
        action: &StepControlAction,
        cx: &mut Context<Self>,
    ) {
        let mut state = self.step_view(turn_number);
        match action {
            StepControlAction::ToggleFilter(tool) => {
                state.filter = if state.filter.as_deref() == Some(tool.as_str()) {
                    None
                } else {
                    Some(tool.clone())
                };
            }
            StepControlAction::ClearFilter => state.filter = None,
            StepControlAction::Tail => state.mode = Some(StepListMode::Tail),
            StepControlAction::All => state.mode = Some(StepListMode::All),
        }
        self.view.step_views.insert(turn_number as i64, state);
        cx.notify();
    }

    /// Apply one step-list control patch.
    pub fn patch_step_view(
        &mut self,
        turn_number: f64,
        patch: StepViewState,
        cx: &mut Context<Self>,
    ) {
        self.view.step_views.insert(turn_number as i64, patch);
        cx.notify();
    }

    /// Begin an older-page request. The host's injected paging closure owns the
    /// async Session operation; this method performs exact duplicate/exhaustion
    /// suppression and captures prepend metrics.
    pub fn begin_load_older(&mut self) -> bool {
        if self.page_status == OlderPageStatus::Loading
            || self.page_status == OlderPageStatus::Exhausted
            || self.snapshot.turns.is_empty()
        {
            return false;
        }
        let top = -self.scroll.offset().y;
        let height = self.scroll.max_offset().height + self.scroll.bounds().size.height;
        self.pending_prepend = Some(PendingPrepend {
            height: f32::from(height),
            top: f32::from(top),
            first_turn: self.snapshot.turns.first().map(|turn| turn.turn),
        });
        self.page_status = OlderPageStatus::Loading;
        self.requested_older = true;
        if let Some(loader) = self.older_loader.clone() {
            loader();
        }
        true
    }

    /// Consume whether the host must invoke its injected async page loader.
    pub fn take_load_older_request(&mut self) -> bool {
        let requested = self.requested_older;
        self.requested_older = false;
        requested
    }

    /// Apply the outcome of the injected loader.
    pub fn finish_load_older_state(&mut self, result: Result<LoadOlderResult, ()>) {
        match result {
            Err(()) => {
                self.page_status = OlderPageStatus::Failed;
                self.pending_prepend = None;
            }
            Ok(LoadOlderResult::Grew) => {
                self.page_status = OlderPageStatus::Ready;
                // `pending_prepend` survives until the next layout applies it.
            }
            Ok(LoadOlderResult::Exhausted) => {
                self.page_status = OlderPageStatus::Exhausted;
                self.pending_prepend = None;
            }
            Ok(LoadOlderResult::Retry) => {
                self.page_status = OlderPageStatus::Ready;
                self.pending_prepend = None;
            }
        }
    }

    /// Apply the loader outcome and schedule one GPUI repaint.
    pub fn finish_load_older(
        &mut self,
        result: Result<LoadOlderResult, ()>,
        cx: &mut Context<Self>,
    ) {
        self.finish_load_older_state(result);
        cx.notify();
    }

    /// React to the scroll offset: crossing 64px from the top starts paging.
    pub fn handle_scroll(&mut self, cx: &mut Context<Self>) {
        if f32::from(-self.scroll.offset().y) <= LOAD_OLDER_THRESHOLD && self.begin_load_older() {
            cx.notify();
        }
    }

    /// Rows currently rendered in source-table order.
    pub fn rows(&self) -> Vec<StatsRowModel> {
        let now = self.now;
        let scale_turns: Vec<_> = if self.visible_turns.is_empty() {
            self.snapshot.turns.iter().collect()
        } else {
            self.snapshot
                .turns
                .iter()
                .filter(|turn| self.visible_turns.contains(&(turn.turn as i64)))
                .collect()
        };
        let turn_scale = scale_turns.iter().fold(0.0, |max, turn| {
            total_span(&TimeValues::from(*turn), now)
                .map_or(max, |span| if span > max { span } else { max })
        });
        let mut turn_deltas = std::collections::BTreeMap::new();
        if self.view.show_context_delta {
            let mut previous = None;
            for turn in &self.snapshot.turns {
                let value = turn_context(turn, self.view.context_mode);
                if is_number(previous) && is_number(value) && value != previous {
                    turn_deltas.insert(
                        turn.turn as i64,
                        value.unwrap_or(0.0) - previous.unwrap_or(0.0),
                    );
                }
                if is_number(value) {
                    previous = value;
                }
            }
        }
        let mut rows = Vec::new();
        for turn in &self.snapshot.turns {
            rows.extend(turn_row_models(
                turn,
                self.is_turn_open(turn.turn),
                &self.step_view(turn.turn),
                now,
                turn_scale,
                self.view.context_mode,
                self.view.show_events,
                self.view.show_context_delta,
                turn_deltas.get(&(turn.turn as i64)).copied(),
            ));
        }
        rows
    }

    /// Footer totals for the loaded window. Projection-backed full-session
    /// totals are owned by the cross-lane projection service and can be passed
    /// through the same row model by the host adapter.
    pub fn totals_row(&self) -> Option<StatsRowModel> {
        if !self.view.show_totals || self.snapshot.turns.is_empty() {
            return None;
        }
        if let Some(full) = totals_from_projections(
            self.projection_stats.as_ref(),
            self.projection_usage.as_ref(),
        ) {
            return Some(totals_row_model(&full, true, self.now));
        }
        Some(totals_row_model(
            &aggregate_totals(&self.snapshot.turns),
            false,
            self.now,
        ))
    }

    fn switch(&mut self, control: ToolbarControl, cx: &mut Context<Self>) {
        match control {
            ToolbarControl::Totals => self.view.show_totals = !self.view.show_totals,
            ToolbarControl::Events => self.view.show_events = !self.view.show_events,
            ToolbarControl::ContextDelta => {
                self.view.show_context_delta = !self.view.show_context_delta
            }
            ToolbarControl::ContextLatest => self.view.context_mode = ContextMode::Latest,
            ToolbarControl::ContextCumulative => self.view.context_mode = ContextMode::Cumulative,
        }
        cx.notify();
    }

    fn cell(text: impl Into<SharedString>, width_percent: f32, strong: bool) -> impl IntoElement {
        div()
            .w(relative(width_percent / 100.0))
            .min_w_0()
            .overflow_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
            .px(px(8.))
            .text_size(px(12.))
            .line_height(px(15.))
            .text_color(rgb(if strong {
                LABEL_PRIMARY
            } else {
                LABEL_SECONDARY
            }))
            .child(text.into())
    }

    fn tool_tone_color(tone: usize) -> u32 {
        match tone % 8 {
            0 => BUSINESS_PRIMARY,
            1 => 0x22c55e,
            2 => 0xf59e0b,
            3 => 0xf25a5a,
            4 => 0x5686fe,
            5 => 0x4ed17e,
            6 => 0xdd8629,
            _ => 0x81838c,
        }
    }

    fn did_cell_element(row: &StatsRowModel, width: f32, strong: bool) -> AnyElement {
        if row.did_tools.is_empty() {
            return Self::cell(row.did.clone(), width, strong).into_any_element();
        }
        let mut pills = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .max_w(px(380.));
        for item in &row.did_tools {
            let color = Self::tool_tone_color(tone_index(Some(item.name.as_str())));
            pills = pills.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(div().size(px(6.)).rounded_full().bg(rgb(color)))
                    .child(format!(
                        "{} ×{}",
                        item.name,
                        super::locale::format_number(item.count)
                    )),
            );
        }
        let mut content = div()
            .flex()
            .flex_col()
            .min_w_0()
            .text_size(px(11.))
            .line_height(px(15.))
            .text_color(rgb(if strong {
                LABEL_PRIMARY
            } else {
                LABEL_SECONDARY
            }))
            .child(pills);
        if let Some(output) = row.did_output.filter(|output| *output > 0.0) {
            content = content.child(div().text_color(rgb(LABEL_TERTIARY)).child(translate(
                "did.output",
                &[("chars", super::format::format_chars(Some(output)))],
            )));
        }
        let total = row
            .did_tools
            .iter()
            .fold(0.0, |sum, item| sum + item.count.max(0.0));
        if total > 0.0 {
            let mut mix = div()
                .h(px(4.))
                .max_w(px(380.))
                .mt(px(5.))
                .rounded(px(2.))
                .bg(rgb(BG_LAYER_2))
                .overflow_hidden()
                .flex();
            for item in &row.did_tools {
                mix = mix.child(
                    div()
                        .h_full()
                        .w(relative((item.count.max(0.0) / total) as f32))
                        .bg(rgb(Self::tool_tone_color(tone_index(Some(
                            item.name.as_str(),
                        ))))),
                );
            }
            content = content.child(mix);
        }
        div()
            .w(relative(width / 100.0))
            .min_w_0()
            .overflow_hidden()
            .px(px(8.))
            .py(px(6.))
            .child(content)
            .into_any_element()
    }

    fn time_cell(breakdown: &TimeBreakdown, width_percent: f32, turn_like: bool) -> AnyElement {
        let cell = div()
            .w(relative(width_percent / 100.0))
            .min_w_0()
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(6.));
        if breakdown.total.is_none() || breakdown.total <= Some(0.0) {
            return cell
                .child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .text_color(rgb(LABEL_SECONDARY))
                        .child(breakdown.text.clone()),
                )
                .into_any_element();
        }
        let total = breakdown.total.unwrap_or(0.0).max(0.000_001);
        let mut track = div()
            .flex_1()
            .min_w(px(if turn_like { 40. } else { 32. }))
            .h(px(if turn_like { 14. } else { 6. }))
            .rounded(px(2.))
            .bg(rgb(BG_LAYER_2))
            .overflow_hidden();
        if turn_like {
            track = track.border(px(0.5)).border_color(rgb(BORDER_L2));
        }
        let mut fill = div()
            .h_full()
            .w(relative(breakdown.share.clamp(0.0, 1.0) as f32))
            .overflow_hidden()
            .flex();
        for segment in &breakdown.segments {
            let color = match segment.kind {
                "ttft" => TTFT_BLUE,
                "decode" => BUSINESS_PRIMARY,
                "tool" => TOOL_ORANGE,
                _ => GRAY_REST,
            };
            fill = fill.child(
                div()
                    .h_full()
                    .w(relative((segment.weight / total) as f32))
                    .bg(rgb(color))
                    .when(segment.kind == "ttft", |element| element.opacity(0.5)),
            );
        }
        track = track.child(fill);
        cell.child(track)
            .child(
                div()
                    .flex_none()
                    .min_w(px(58.))
                    .text_size(px(11.))
                    .text_color(rgb(if breakdown.running {
                        BUSINESS_PRIMARY
                    } else {
                        LABEL_SECONDARY
                    }))
                    .child(if breakdown.running {
                        format!("≥ {}", breakdown.text)
                    } else {
                        breakdown.text.clone()
                    }),
            )
            .into_any_element()
    }

    fn prompt_cell_element(
        &self,
        row: &StatsRowModel,
        strong: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = COLUMN_WIDTHS_PERCENT[1];
        if row.prompt_images.is_empty() && row.prompt_label.is_empty() {
            return Self::cell(row.prompt.clone(), width, strong).into_any_element();
        }
        let turn = row.turn;
        let count = row.prompt_images.len();
        let preview_open = self
            .image_previews
            .get(&(turn as i64))
            .is_some_and(|state| state.open);
        let first = row.prompt_images[0].clone();
        let ready = self.image_urls.contains_key(&first.attachment_id);
        let failed = self.image_failures.contains(&first.attachment_id);
        let loading = self.image_loading.contains(&first.attachment_id);
        let pill_text = if failed {
            translate("imagePreview.failed", &[])
        } else if loading {
            translate("imagePreview.loading", &[])
        } else {
            translate("turn.images", &[("count", count.to_string())])
        };
        let trigger_pill = (!row.prompt_label.is_empty()).then(|| {
            div()
                .px(px(4.))
                .h(px(18.))
                .rounded(px(4.))
                .border(px(0.5))
                .border_color(rgb(BORDER_L2))
                .text_color(rgb(LABEL_SECONDARY))
                .text_size(px(11.))
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(row.prompt_label.clone())
        });
        let pill = div()
            .id(SharedString::from(format!("images:{}", row.key)))
            .px(px(4.))
            .h(px(18.))
            .rounded_full()
            .border(px(0.5))
            .border_color(rgb(if failed { 0xf25a5a } else { BORDER_L2 }))
            .text_color(rgb(if ready {
                LABEL_PRIMARY
            } else {
                LABEL_SECONDARY
            }))
            .cursor_pointer()
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                this.set_image_preview_open(turn, *over, cx);
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_prompt_image(turn, &first, cx);
                cx.stop_propagation();
            }))
            .child(pill_text);
        let mut cell = div()
            .id(SharedString::from(format!("prompt:{}", row.key)))
            .w(relative(width / 100.0))
            .min_w_0()
            .overflow_hidden()
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(px(12.))
            .line_height(px(15.))
            .text_color(rgb(if strong {
                LABEL_PRIMARY
            } else {
                LABEL_SECONDARY
            }))
            .children(trigger_pill)
            .child(pill);
        if !row.prompt.is_empty() {
            cell = cell.child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(row.prompt.clone()),
            );
        }
        if preview_open {
            let mut strip = div().flex().items_center().gap(px(3.));
            for (index, attachment) in row.prompt_images.iter().enumerate() {
                if let Some(src) = self.image_urls.get(&attachment.attachment_id) {
                    strip = strip.child(
                        img(SharedString::from(src.clone()))
                            .size(px(28.))
                            .rounded(px(3.))
                            .object_fit(ObjectFit::Cover),
                    );
                } else {
                    strip = strip.child(
                        div()
                            .size(px(28.))
                            .rounded(px(3.))
                            .bg(rgb(BG_LAYER_2))
                            .child(if self.image_failures.contains(&attachment.attachment_id) {
                                "!"
                            } else {
                                "…"
                            }),
                    );
                }
                let _ = index;
            }
            cell = cell.child(strip);
        }
        if !row.prompt_title.is_empty() {
            let title = SharedString::from(row.prompt_title.clone());
            cell = cell.tooltip(move |_window, cx| cx.new(|_| StatsTooltip(title.clone())).into());
        }
        cell.into_any_element()
    }

    fn code_lines_element(lines: &[super::table::CodeLine], wrap: bool, id: &str) -> AnyElement {
        let (shown, cap) = cap_code_lines(lines);
        let mut pre = div()
            .id(SharedString::from(format!("code:{id}")))
            .w_full()
            .min_w_0()
            .px(px(8.))
            .py(px(6.))
            .max_h(px(320.))
            .overflow_y_scroll()
            .font_family("monospace")
            .text_size(px(12.))
            .line_height(px(18.))
            .flex()
            .flex_col();
        if wrap {
            pre = pre.whitespace_normal();
        } else {
            pre = pre.whitespace_nowrap();
        }
        for line in shown {
            let (color, text) = match line.sign {
                '+' => (0x22c55e, format!("+ {}", line.text)),
                '−' => (0xf25a5a, format!("− {}", line.text)),
                _ => (LABEL_SECONDARY, line.text.clone()),
            };
            pre = pre.child(div().text_color(rgb(color)).child(text));
        }
        if let Some((shown, total)) = cap {
            pre = pre.child(div().text_color(rgb(LABEL_TERTIARY)).child(translate(
                "detail.lineCap",
                &[("shown", shown.to_string()), ("total", total.to_string())],
            )));
        }
        pre.into_any_element()
    }

    fn call_body_element(body: &CallBodyModel, wrap: bool, id: &str) -> AnyElement {
        match body {
            CallBodyModel::RawArguments { lines } => div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_color(rgb(LABEL_TERTIARY))
                        .child(translate("detail.args", &[])),
                )
                .child(Self::code_lines_element(lines, true, id))
                .into_any_element(),
            CallBodyModel::Diff { lines } => div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_color(rgb(LABEL_TERTIARY))
                        .child(translate("detail.diff", &[])),
                )
                .child(Self::code_lines_element(lines, wrap, id))
                .into_any_element(),
            CallBodyModel::File { path, lines } => div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_color(rgb(LABEL_TERTIARY)).child(format!(
                        "{} · {}",
                        path.clone()
                            .unwrap_or_else(|| translate("detail.file", &[])),
                        translate(
                            "detail.lines",
                            &[(
                                "lines",
                                super::format::format_tokens(Some(lines.len() as f64))
                            )]
                        ),
                    )))
                .child(Self::code_lines_element(lines, wrap, id))
                .into_any_element(),
            CallBodyModel::Text {
                lines,
                truncated_chars,
            } => {
                let mut element = div().flex().flex_col().gap(px(4.));
                if let Some(chars) = truncated_chars {
                    element =
                        element.child(div().text_color(rgb(LABEL_TERTIARY)).child(translate(
                            "detail.truncated",
                            &[("chars", super::format::format_tokens(Some(*chars)))],
                        )));
                }
                element
                    .child(Self::code_lines_element(lines, wrap, id))
                    .into_any_element()
            }
            CallBodyModel::Empty => div()
                .text_color(rgb(LABEL_TERTIARY))
                .child(translate("detail.emptyBody", &[]))
                .into_any_element(),
        }
    }

    fn detail_element(
        &self,
        row: &StatsRowModel,
        detail: &StepDetailModel,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let turn_number = row.turn;
        let mut container = div()
            .w_full()
            .min_w_0()
            .pl(px(22.))
            .pr(px(8.))
            .pt(px(6.))
            .pb(px(12.))
            .border_b(px(0.5))
            .border_color(rgb(BORDER_L1))
            .flex()
            .flex_col()
            .gap(px(8.))
            .text_size(px(13.))
            .line_height(px(18.))
            .text_color(rgb(LABEL_SECONDARY));
        if let Some(answer) = detail.answer_body.as_ref() {
            let mut section = div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .flex()
                        .gap(px(4.))
                        .child(translate("detail.answer", &[]))
                        .child(div().text_color(rgb(LABEL_TERTIARY)).child(translate(
                            "detail.chars",
                            &[(
                                "chars",
                                super::format::format_tokens(Some(detail.answer_chars)),
                            )],
                        ))),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("answer:{}", row.key)))
                        .px(px(8.))
                        .py(px(8.))
                        .rounded(px(6.))
                        .bg(rgb(BG_LAYER_2))
                        .max_h(px(420.))
                        .overflow_y_scroll()
                        .text_color(rgb(LABEL_PRIMARY))
                        .whitespace_normal()
                        .child(answer.clone()),
                );
            if detail.answer_truncated {
                section = section.child(
                    div()
                        .text_color(rgb(LABEL_TERTIARY))
                        .child(translate("detail.answer.truncated", &[])),
                );
            }
            container = container.child(section);
        }
        if detail.all_calls > 0.0 || detail.hidden_calls > 0.0 {
            let wrap = detail.wrap;
            let wrap_button = div()
                .id(SharedString::from(format!("wrap:{}", row.key)))
                .px(px(6.))
                .h(px(18.))
                .rounded_full()
                .border(px(0.5))
                .border_color(rgb(if wrap { BUSINESS_PRIMARY } else { BORDER_L2 }))
                .cursor_pointer()
                .on_click(
                    cx.listener(move |this, _, _, cx| this.toggle_detail_wrap(turn_number, cx)),
                )
                .child(translate("detail.wrap", &[]));
            let mut head = div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(translate(
                    "detail.calls",
                    &[("count", super::locale::format_number(detail.all_calls))],
                ))
                .child(wrap_button);
            if detail.output_chars > 0.0 {
                head = head.child(div().text_color(rgb(LABEL_TERTIARY)).child(translate(
                    "detail.chars",
                    &[(
                        "chars",
                        super::format::format_tokens(Some(detail.output_chars)),
                    )],
                )));
            }
            container = container.child(head);
        }
        for (index, block) in detail.blocks.iter().enumerate() {
            let call_id = row.key.clone() + ":" + &index.to_string();
            let raw_active = matches!(block.body, CallBodyModel::RawArguments { .. });
            let copy_key = format!("copy:{call_id}");
            let copy_status = self
                .copy_states
                .get(&copy_key)
                .copied()
                .unwrap_or(CopyStatus::Idle);
            let copy_text = block.clipboard_value.clone();
            let mut head = div().flex().items_center().gap(px(5.)).child(
                div()
                    .text_color(rgb(BUSINESS_PRIMARY))
                    .child(block.name.clone().unwrap_or_else(|| "?".into())),
            );
            if let Some(hint) = block.hint.as_ref() {
                head = head.child(div().text_color(rgb(LABEL_SECONDARY)).child(hint.clone()));
            }
            if !block.meta.is_empty() {
                head = head.child(
                    div()
                        .text_color(rgb(LABEL_TERTIARY))
                        .child(format!("· {}", block.meta.join(" · "))),
                );
            }
            if block.error {
                head = head.child(
                    div()
                        .h(px(19.))
                        .px(px(6.))
                        .rounded(px(2.))
                        .bg(rgb(0xf25a5a))
                        .text_color(rgb(0x151517))
                        .text_size(px(10.))
                        .font_weight(gpui::FontWeight::BOLD)
                        .flex()
                        .items_center()
                        .child(translate("tool.failed", &[("count", "1".into())])),
                );
            }
            if block.has_raw {
                let raw_id = SharedString::from(format!("raw:{call_id}"));
                let raw_call_id = block.call_id.clone();
                head = head.child(
                    div()
                        .id(raw_id)
                        .px(px(4.))
                        .rounded(px(3.))
                        .border(px(0.5))
                        .border_color(rgb(if raw_active {
                            BUSINESS_PRIMARY
                        } else {
                            BORDER_L2
                        }))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_call_raw(turn_number, raw_call_id.clone(), cx);
                        }))
                        .child("{}"),
                );
            }
            if !copy_text.is_empty() {
                let id = SharedString::from(copy_key.clone());
                head = head.child(
                    div()
                        .id(id)
                        .px(px(4.))
                        .rounded(px(3.))
                        .cursor_pointer()
                        .text_color(rgb(if copy_status == CopyStatus::Copied {
                            0x22c55e
                        } else {
                            LABEL_SECONDARY
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.copy_detail_text(copy_key.clone(), copy_text.clone(), cx);
                        }))
                        .child(copy_status.label()),
                );
            }
            container = container.child(
                div()
                    .mb(px(10.))
                    .border(px(0.5))
                    .border_color(rgb(BORDER_L2))
                    .rounded(px(6.))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .h(px(26.))
                            .px(px(8.))
                            .bg(rgb(BG_LAYER_2))
                            .flex()
                            .items_center()
                            .child(head),
                    )
                    .child(Self::call_body_element(
                        &block.body,
                        detail.wrap,
                        &block.call_id,
                    )),
            );
        }
        if detail.hidden_calls > 0.0 {
            container = container.child(div().text_color(rgb(LABEL_TERTIARY)).child(translate(
                "detail.hidden",
                &[
                    ("count", super::locale::format_number(detail.hidden_calls)),
                    ("limit", super::fold::CALL_LIMIT.to_string()),
                ],
            )));
        }
        container.into_any_element()
    }

    fn row_element(&self, row: StatsRowModel, cx: &mut Context<Self>) -> AnyElement {
        let strong = matches!(row.kind, RowKind::Turn);
        let detail = matches!(row.kind, RowKind::StepDetail | RowKind::StepControls);
        let bg = match row.kind {
            RowKind::Compaction | RowKind::Event => rgb(BG_LAYER_2),
            _ if row.error => rgb(0x342728),
            _ => rgb(BG_LAYER_1),
        };
        let scope_text = if row.markers.is_empty() {
            row.scope.clone()
        } else {
            format!(
                "{} {}",
                row.scope,
                row.markers
                    .iter()
                    .map(|(text, _)| text.clone())
                    .collect::<Vec<_>>()
                    .join(" ")
            )
        };
        let mut element = div()
            .id(SharedString::from(row.key.clone()))
            .flex()
            .w_full()
            .min_h(px(if detail { 24. } else { 30. }))
            .border_b(px(0.5))
            .border_color(rgb(if strong { BORDER_L2 } else { BORDER_L1 }))
            .bg(bg)
            .text_color(rgb(LABEL_SECONDARY));
        if detail {
            if row.kind == RowKind::StepControls {
                let mut controls = div()
                    .w_full()
                    .min_w_0()
                    .px(px(22.))
                    .py(px(5.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.))
                    .text_color(rgb(LABEL_SECONDARY));
                let mut chunks = row.did.split(" · ");
                if let Some(total) = chunks.next() {
                    controls = controls.child(div().flex_none().child(total.to_owned()));
                }
                for action in row.actions.iter().cloned() {
                    let id = SharedString::from(format!("control:{}:{:?}", row.key, action.action));
                    let caption = action.caption.clone();
                    let active = action.active;
                    let tool_tone = match &action.action {
                        StepControlAction::ToggleFilter(tool) => {
                            Some(Self::tool_tone_color(tone_index(Some(tool.as_str()))))
                        }
                        _ => None,
                    };
                    let turn_number = row.turn;
                    controls = controls.child(
                        div()
                            .id(id)
                            .px(px(6.))
                            .h(px(19.))
                            .rounded(px(2.))
                            .border(px(0.5))
                            .border_color(rgb(if active { BUSINESS_PRIMARY } else { BORDER_L2 }))
                            .bg(rgb(BG_LAYER_2))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.apply_step_control(turn_number, &action.action, cx);
                            }))
                            .children(tool_tone.map(|color| {
                                div()
                                    .size(px(6.))
                                    .rounded_full()
                                    .bg(rgb(color))
                                    .into_any_element()
                            }))
                            .child(caption),
                    );
                }
                element = element.child(controls);
            } else if row.kind == RowKind::StepDetail {
                if let Some(detail) = row.detail.as_ref() {
                    element = element.child(self.detail_element(&row, detail, cx));
                } else {
                    element = element.child(div().w_full().child(row.did.clone()));
                }
            } else {
                element = element.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px(px(22.))
                        .py(px(6.))
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .whitespace_normal()
                        .child(row.did.clone()),
                );
            }
        } else {
            if row.kind == RowKind::Totals {
                element = element
                    .child(Self::cell(
                        scope_text.clone(),
                        COLUMN_WIDTHS_PERCENT[0] + COLUMN_WIDTHS_PERCENT[1],
                        strong,
                    ))
                    .child(Self::cell("", COLUMN_WIDTHS_PERCENT[2], strong));
            } else {
                element = element
                    .child(Self::cell(
                        scope_text.clone(),
                        COLUMN_WIDTHS_PERCENT[0],
                        strong,
                    ))
                    .child(self.prompt_cell_element(&row, strong, cx))
                    .child(Self::did_cell_element(
                        &row,
                        COLUMN_WIDTHS_PERCENT[2],
                        strong,
                    ));
            }
            element = element.child(Self::cell(
                match row.context_delta.as_ref() {
                    Some(delta) => format!("{} {}", row.context, delta),
                    None => row.context.clone(),
                },
                COLUMN_WIDTHS_PERCENT[3],
                strong,
            ));
            for (index, metric) in row.metrics.iter().enumerate() {
                element = element.child(Self::cell(
                    metric.text.clone(),
                    COLUMN_WIDTHS_PERCENT[4 + index],
                    strong,
                ));
            }
            element = element.child(Self::time_cell(
                &row.time,
                COLUMN_WIDTHS_PERCENT[10],
                row.kind == RowKind::Turn || row.kind == RowKind::Totals,
            ));
        }
        if row.clickable {
            let row_kind = row.kind;
            let turn = row.turn;
            let step = row.step;
            element = element
                .cursor_pointer()
                .focusable()
                .tab_index(0)
                .on_click(cx.listener(move |this, _, _, cx| match row_kind {
                    RowKind::Turn => this.toggle_turn(turn, cx),
                    RowKind::Step => {
                        if let Some(step) = step {
                            this.toggle_step_detail(turn, step, cx);
                        }
                    }
                    RowKind::StepControls => {
                        let mut state = this.step_view(turn);
                        state.mode = Some(super::table::StepListMode::All);
                        this.patch_step_view(turn, state, cx);
                    }
                    _ => {}
                }))
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                    if event.is_held || !matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        return;
                    }
                    match row_kind {
                        RowKind::Turn => this.toggle_turn(turn, cx),
                        RowKind::Step => {
                            if let Some(step) = step {
                                this.toggle_step_detail(turn, step, cx);
                            }
                        }
                        _ => return,
                    }
                    cx.stop_propagation();
                }));
        }
        if !row.title.is_empty() {
            let title = row.title.clone();
            element = element.tooltip(move |_, cx: &mut App| {
                cx.new(|_| StatsTooltip(SharedString::from(title.clone())))
                    .into()
            });
        }
        element.into_any_element()
    }

    fn switch_control(
        &self,
        id: &'static str,
        label: String,
        checked: bool,
        control: ToolbarControl,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(5.))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.switch(control, cx)))
            .child(
                div()
                    .text_color(rgb(LABEL_SECONDARY))
                    .text_size(px(11.))
                    .child(label),
            )
            .child(
                div()
                    .w(px(28.))
                    .h(px(16.))
                    .rounded_full()
                    .bg(rgb(if checked { BUSINESS_PRIMARY } else { BORDER_L2 }))
                    .p(px(2.))
                    .flex()
                    .justify_start()
                    .when(checked, |element| element.justify_end())
                    .child(div().size(px(12.)).rounded_full().bg(rgb(0xffffff))),
            )
            .into_any_element()
    }

    fn context_mode_button(
        &self,
        id: &'static str,
        caption: String,
        active: bool,
        control: ToolbarControl,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(id)
            .px(px(7.))
            .h(px(20.))
            .rounded(px(4.))
            .bg(rgb(if active { 0x303845 } else { BG_LAYER_1 }))
            .text_color(rgb(if active {
                LABEL_PRIMARY
            } else {
                LABEL_SECONDARY
            }))
            .text_size(px(11.))
            .flex()
            .items_center()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.switch(control, cx)))
            .child(caption)
            .into_any_element()
    }

    fn toolbar_button(
        &self,
        id: &'static str,
        caption: String,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut element = div()
            .id(id)
            .px(px(8.))
            .h(px(24.))
            .rounded(px(4.))
            .border(px(0.5))
            .border_color(rgb(BORDER_L2))
            .text_size(px(12.))
            .flex()
            .items_center()
            .text_color(rgb(if enabled {
                LABEL_PRIMARY
            } else {
                LABEL_TERTIARY
            }))
            .child(caption);
        if enabled {
            element = element
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_all_turns(cx);
                }));
        } else {
            element = element.opacity(0.55);
        }
        element.into_any_element()
    }
}

#[derive(Clone, Copy)]
enum ToolbarControl {
    Totals,
    Events,
    ContextDelta,
    ContextLatest,
    ContextCumulative,
}

impl Render for StatsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.initialized && !self.snapshot.turns.is_empty() {
            self.initialized = true;
            self.scroll.scroll_to_bottom();
            if !self.auto_loaded {
                self.auto_loaded = true;
                self.begin_load_older();
            }
        } else if let Some(pending) = self.pending_prepend {
            let first = self.snapshot.turns.first().map(|turn| turn.turn);
            if first != pending.first_turn {
                self.pending_prepend = None;
                let height = self.scroll.max_offset().height + self.scroll.bounds().size.height;
                let delta = (f32::from(height) - pending.height).max(0.0);
                let target = pending.top + delta;
                self.scroll
                    .set_offset(gpui::point(self.scroll.offset().x, px(-target)));
            }
        }

        let mut header = div()
            .flex()
            .w_full()
            .border_b(px(0.5))
            .border_color(rgb(BORDER_L2))
            .bg(rgb(BG_LAYER_1))
            .text_color(rgb(LABEL_TERTIARY));
        let headings = [
            translate("column.scope", &[]),
            translate("column.prompt", &[]),
            translate("column.did", &[]),
            translate("column.context", &[]),
            translate("column.output", &[]),
            translate("column.cache", &[]),
            translate("column.ttft", &[]),
            translate("column.model", &[]),
            translate("column.tps", &[]),
            translate("column.tool", &[]),
            translate("column.time", &[]),
        ];
        for (index, heading) in headings.iter().enumerate() {
            header = header.child(
                div()
                    .w(relative(COLUMN_WIDTHS_PERCENT[index] / 100.0))
                    .px(px(8.))
                    .py(px(4.))
                    .text_size(px(12.))
                    .line_height(px(15.))
                    .child(heading.clone()),
            );
        }

        let older = if self.snapshot.turns.is_empty() {
            None
        } else {
            let (text, enabled) = match self.page_status {
                OlderPageStatus::Loading => (translate("loadOlder.loading", &[]), false),
                OlderPageStatus::Exhausted => (translate("loadOlder.done", &[]), false),
                OlderPageStatus::Failed => (translate("loadOlder.failed", &[]), true),
                OlderPageStatus::Ready => (translate("loadOlder", &[]), true),
            };
            let mut button = div()
                .id("stats-load-older")
                .px(px(8.))
                .py(px(2.))
                .rounded(px(4.))
                .text_size(px(12.))
                .text_color(rgb(if enabled {
                    LABEL_PRIMARY
                } else {
                    LABEL_SECONDARY
                }))
                .child(text);
            if enabled {
                button = button
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.begin_load_older() {
                            cx.notify();
                        }
                    }));
            }
            Some(
                div()
                    .flex()
                    .justify_center()
                    .pt(px(14.))
                    .pb(px(10.))
                    .child(button)
                    .into_any_element(),
            )
        };

        let mut rows = Vec::new();
        if self.snapshot.turns.is_empty() {
            rows.push(
                div()
                    .py(px(24.))
                    .text_color(rgb(LABEL_SECONDARY))
                    .child(translate("empty", &[]))
                    .into_any_element(),
            );
        } else {
            for row in self.rows() {
                rows.push(self.row_element(row, cx));
            }
            if let Some(totals) = self.totals_row() {
                rows.push(self.row_element(totals, cx));
            }
        }

        let content = div()
            .id("stats-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .px(px(20.))
            .pb(px(16.))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_scroll_wheel(cx.listener(|this, _, _, cx| this.handle_scroll(cx)))
            .children(older)
            .children(rows);

        let summary = translate(
            "summary",
            &[
                (
                    "turns",
                    super::locale::format_number(self.snapshot.turns.len() as f64),
                ),
                (
                    "steps",
                    super::locale::format_number(self.snapshot.step_count),
                ),
            ],
        );
        let all_open = self.all_open();
        let expand_caption = if all_open {
            translate("collapse.all", &[])
        } else {
            translate("expand.all", &[])
        };
        let controls = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(self.switch_control(
                "stats-show-totals",
                translate("table.showTotals", &[]),
                self.view.show_totals,
                ToolbarControl::Totals,
                cx,
            ))
            .child(self.switch_control(
                "stats-show-events",
                translate("event.show", &[]),
                self.view.show_events,
                ToolbarControl::Events,
                cx,
            ))
            .child(self.switch_control(
                "stats-show-context-delta",
                translate("context.delta.show", &[]),
                self.view.show_context_delta,
                ToolbarControl::ContextDelta,
                cx,
            ))
            .child(
                div()
                    .text_color(rgb(LABEL_SECONDARY))
                    .text_size(px(11.))
                    .child(translate("contextMode.label", &[])),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .rounded(px(5.))
                    .border(px(0.5))
                    .border_color(rgb(BORDER_L2))
                    .overflow_hidden()
                    .child(self.context_mode_button(
                        "stats-context-latest",
                        translate("contextMode.latest", &[]),
                        self.view.context_mode == ContextMode::Latest,
                        ToolbarControl::ContextLatest,
                        cx,
                    ))
                    .child(self.context_mode_button(
                        "stats-context-cumulative",
                        translate("contextMode.cumulative", &[]),
                        self.view.context_mode == ContextMode::Cumulative,
                        ToolbarControl::ContextCumulative,
                        cx,
                    )),
            )
            .child(self.toolbar_button(
                "stats-expand-all",
                expand_caption,
                !self.snapshot.turns.is_empty(),
                cx,
            ));

        div()
            .relative()
            .flex()
            .flex_col()
            .h_full()
            .min_h_0()
            .pb(px(160.))
            .overflow_hidden()
            .text_color(rgb(LABEL_PRIMARY))
            .text_size(px(12.))
            .children((!self.snapshot.turns.is_empty()).then(|| {
                div()
                    .flex_none()
                    .px(px(20.))
                    .pt(px(12.))
                    .bg(rgb(BG_LAYER_1))
                    .child(header)
                    .into_any_element()
            }))
            .child(content)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mx(px(20.))
                    .mt(px(8.))
                    .py(px(8.))
                    .border_t(px(0.5))
                    .border_color(rgb(BORDER_L1))
                    .child(div().text_color(rgb(LABEL_SECONDARY)).child(summary))
                    .child(controls),
            )
            .children(self.lightbox.as_ref().map(|image| {
                div()
                    .id("stats-lightbox")
                    .absolute()
                    .inset_0()
                    .bg(rgb(0x00000099))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.close_lightbox(cx)))
                    .child(
                        img(SharedString::from(image.src.clone()))
                            .max_w(relative(0.9))
                            .max_h(relative(0.9))
                            .object_fit(ObjectFit::Contain),
                    )
                    .into_any_element()
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u055c::{TOOL_TONE_COUNT, tool_tone};
    use crate::units::u072a::contract::StatsTurnMetrics;
    use crate::units::u072a::table::TOTAL_COLUMNS;

    #[test]
    fn paging_status_follows_loader_outcomes() {
        let mut snapshot = StatsSnapshot::default();
        snapshot.turns.push(StatsTurnMetrics {
            turn: 1.0,
            steps: Vec::new(),
            start_time: None,
            context: None,
            ttft: None,
            ttft_pending: 0.0,
            model: None,
            model_pending: 0.0,
            decode: None,
            tps: None,
            output: None,
            tool: None,
            tool_wall: None,
            tool_pending: 0.0,
            tools: Vec::new(),
            cache_hit: None,
            cache_read: None,
            cache_write: None,
            cache_context: None,
            retries: 0.0,
            tool_errors: 0.0,
            tool_output: 0.0,
            last_step_wall: None,
            running: false,
            interrupted: false,
            aborted: false,
            wall: None,
            compactions: Vec::new(),
            events: Vec::new(),
            prompt: None,
            prompt_images: Vec::new(),
            prompt_source: None,
            prompt_sender: None,
            answer: None,
        });
        let mut view = StatsView::new(snapshot);
        assert!(view.begin_load_older());
        assert!(view.take_load_older_request());
        assert!(!view.begin_load_older());
        view.finish_load_older_state(Ok(LoadOlderResult::Exhausted));
        assert_eq!(view.page_status, OlderPageStatus::Exhausted);
        assert!(!view.begin_load_older());
    }

    #[test]
    fn column_widths_and_tones_feed_render_adapter() {
        assert_eq!(COLUMN_WIDTHS_PERCENT.len(), TOTAL_COLUMNS);
        assert_eq!(tool_tone(8), tool_tone(8 % TOOL_TONE_COUNT));
    }
}
