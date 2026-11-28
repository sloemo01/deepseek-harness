//! Native GPUI adapter for the semantic statistics rows.
//!
//! No browser, React runtime, or webview is involved: the semantic rows are
//! lowered directly to GPUI elements and interactions mutate [`ViewState`] in
//! this entity. Logical classes are mapped to the same design tokens and fixed
//! column shares declared by `stats.module.css`.

use super::interactions::{reduce_view_action, semantic_rows};
use super::logic::{
    COPY_FEEDBACK_MS, CopyStatus, IMAGE_PREVIEW_DELAY_MS, LOAD_OLDER_THRESHOLD, StatsTranslate,
    default_turn_open, is_time_running, tr, translate_params,
};
use super::model::{
    COLUMNS, ContextMode, ImageAttachmentRef, LightboxImage, LoadOlderResult, NumericColumn,
    StatsSnapshot, StatsTurnMetrics, TimeState, ViewState,
};
use super::projection::StatsProjectionValues;
use super::totals::aggregate_totals;
use super::tree::{UiAction, UiElement, UiNode, UiTag};
use dsh_session_session_projection::units::u038a::ProjectionSnapshot;
use dsh_ui_prelude::FluentBuilder;
use dsh_ui_prelude::futures::StreamExt;
use dsh_ui_prelude::futures::channel::mpsc;
use dsh_ui_prelude::gpui::{
    AnyElement, App, AppContext, ClipboardItem, Context, Div, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, StyledImage, Task, Timer, Window, div, img, px, relative,
};
use dsh_ui_prelude::scroll::{ScrollFollow, ScrollPosition};
use dsh_ui_prelude::theme::ActiveTheme;
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

/// Host image-cache hook equivalent to `StatsViewInjected.loadImage`.
pub type LoadImage = Arc<
    dyn Fn(ImageAttachmentRef) -> Pin<Box<dyn Future<Output = Result<String, ()>> + Send>>
        + Send
        + Sync,
>;
/// Host older-history hook equivalent to `StatsViewInjected.loadOlder`; `Err`
/// is the native form of a rejected page promise.
pub type LoadOlder = Arc<
    dyn Fn() -> Pin<Box<dyn Future<Output = Result<LoadOlderResult, ()>> + Send>> + Send + Sync,
>;
pub use dsh_client_store::units::u139b::ObservableSnapshot;

/// Keeps one injected snapshot-store subscription alive for as long as the
/// native entity exists.
struct SnapshotObservation {
    stop: Option<Box<dyn Fn() + Send + Sync>>,
    _task: Task<()>,
}

impl Drop for SnapshotObservation {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop();
        }
    }
}

/// Scroll metrics captured before one older page request, applied when its
/// prepended first turn commits.
#[derive(Clone, Copy, Debug)]
struct PendingPrepend {
    position: ScrollPosition,
    first_turn: Option<u64>,
}

/// Observable adapter from the real projection-registry cut to the two typed
/// projections `StatsView` reads (`sessionStats` and `tokenUsage`).
pub struct ProjectionValuesSnapshotSource {
    source: Arc<dyn ObservableSnapshot<ProjectionSnapshot>>,
}

impl ProjectionValuesSnapshotSource {
    pub fn new(source: Arc<dyn ObservableSnapshot<ProjectionSnapshot>>) -> Self {
        Self { source }
    }
}

impl ObservableSnapshot<StatsProjectionValues> for ProjectionValuesSnapshotSource {
    fn get_snapshot(&self) -> StatsProjectionValues {
        StatsProjectionValues::from_projection_snapshot(&self.source.get_snapshot())
    }

    fn subscribe(&self, listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn Fn() + Send + Sync> {
        self.source.subscribe(listener)
    }
}

/// Snapshot sources bound by the business-face injector.
pub struct StatsViewHooks {
    pub stats: Arc<dyn ObservableSnapshot<StatsSnapshot>>,
    /// Typed `sessionStats`/`tokenUsage` values read out of the projection registry.
    pub projections: Arc<dyn ObservableSnapshot<StatsProjectionValues>>,
}

impl StatsViewHooks {
    /// Connect the table directly to the published projection-registry snapshot.
    pub fn from_projection_snapshots(
        stats: Arc<dyn ObservableSnapshot<StatsSnapshot>>,
        projections: Arc<dyn ObservableSnapshot<ProjectionSnapshot>>,
    ) -> Self {
        Self {
            stats,
            projections: Arc::new(ProjectionValuesSnapshotSource::new(projections)),
        }
    }
}

/// Business face injected by the host plugin.
pub struct StatsViewInjected {
    pub hooks: StatsViewHooks,
    pub load_older: LoadOlder,
    pub cancel: Arc<dyn Fn() + Send + Sync>,
    pub load_image: LoadImage,
}

/// Stateful native rows surface. The surrounding conversation view owns snapshot
/// assembly; this entity owns exactly the interactive state `StatsTable.tsx`
/// owns in React.
pub struct StatsRowsView {
    pub turns: Vec<StatsTurnMetrics>,
    pub step_count: u64,
    pub state: ViewState,
    pub translator: StatsTranslate,
    pub now: f64,
    pub projection_values: StatsProjectionValues,
    pub image_loader: Option<LoadImage>,
    pub image_states: BTreeMap<String, super::model::ImageLoad>,
    pub lightbox: Option<LightboxImage>,
    pub copy_states: BTreeMap<String, (CopyStatus, u64)>,
    pub loading_older: bool,
    pub older_exhausted: bool,
    pub older_failed: bool,
    load_older: Option<LoadOlder>,
    cancel: Option<Arc<dyn Fn() + Send + Sync>>,
    stats_observation: Option<SnapshotObservation>,
    projection_observation: Option<SnapshotObservation>,
    visible_turns: BTreeSet<u64>,
    open_hover_cards: BTreeSet<String>,
    hover_generations: BTreeMap<String, u64>,
    pending_prepend: Option<PendingPrepend>,
    scroll: ScrollHandle,
    initialized_scroll: bool,
    auto_loaded: bool,
    running_timer_armed: bool,
}

fn observe_stats_source(
    source: Arc<dyn ObservableSnapshot<StatsSnapshot>>,
    cx: &mut Context<StatsRowsView>,
) -> SnapshotObservation {
    let (tx, mut rx) = mpsc::unbounded::<()>();
    let stop = source.subscribe(Box::new(move || {
        let _ = tx.unbounded_send(());
    }));
    let task_source = source.clone();
    let task = cx.spawn(async move |view, cx| {
        while rx.next().await.is_some() {
            while rx.try_recv().is_ok() {}
            let snapshot = task_source.get_snapshot();
            if view
                .update(cx, |this, cx| {
                    this.update_snapshot(&snapshot, system_time_ms());
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
        }
    });
    SnapshotObservation {
        stop: Some(stop),
        _task: task,
    }
}

fn observe_projection_source(
    source: Arc<dyn ObservableSnapshot<StatsProjectionValues>>,
    cx: &mut Context<StatsRowsView>,
) -> SnapshotObservation {
    let (tx, mut rx) = mpsc::unbounded::<()>();
    let stop = source.subscribe(Box::new(move || {
        let _ = tx.unbounded_send(());
    }));
    let task_source = source.clone();
    let task = cx.spawn(async move |view, cx| {
        while rx.next().await.is_some() {
            while rx.try_recv().is_ok() {}
            let values = task_source.get_snapshot();
            if view
                .update(cx, |this, cx| {
                    this.update_projection_values(values);
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
        }
    });
    SnapshotObservation {
        stop: Some(stop),
        _task: task,
    }
}

impl StatsRowsView {
    pub fn new(translator: StatsTranslate) -> Self {
        Self {
            turns: Vec::new(),
            step_count: 0,
            state: ViewState::default(),
            translator,
            now: 0.0,
            projection_values: StatsProjectionValues::default(),
            image_loader: None,
            image_states: BTreeMap::new(),
            lightbox: None,
            copy_states: BTreeMap::new(),
            loading_older: false,
            older_exhausted: false,
            older_failed: false,
            load_older: None,
            cancel: None,
            stats_observation: None,
            projection_observation: None,
            visible_turns: BTreeSet::new(),
            open_hover_cards: BTreeSet::new(),
            hover_generations: BTreeMap::new(),
            pending_prepend: None,
            scroll: ScrollHandle::new(),
            initialized_scroll: false,
            auto_loaded: false,
            running_timer_armed: false,
        }
    }

    /// Construct the native view from the same business face the TypeScript
    /// `StatsView` receives and subscribe it to both injected snapshot stores.
    pub fn from_injected(
        injected: &StatsViewInjected,
        translator: StatsTranslate,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self::new(translator);
        let snapshot = injected.hooks.stats.get_snapshot();
        view.update_snapshot(&snapshot, system_time_ms());
        view.projection_values = injected.hooks.projections.get_snapshot();
        view.load_older = Some(injected.load_older.clone());
        view.cancel = Some(injected.cancel.clone());
        view.image_loader = Some(injected.load_image.clone());
        view.stats_observation = Some(observe_stats_source(injected.hooks.stats.clone(), cx));
        view.projection_observation = Some(observe_projection_source(
            injected.hooks.projections.clone(),
            cx,
        ));
        view
    }

    /// Create the namespace translator from the verbatim migrated locale tables.
    pub fn translator_for_locale(locale: impl Into<String>) -> StatsTranslate {
        let locale = locale.into();
        Arc::new(move |key, params| {
            let template = crate::units::u055b::locales::copy(&locale, key).unwrap_or(key);
            let args = params
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str()))
                .collect::<Vec<_>>();
            crate::units::u055b::locales::interpolate(template, &args)
        })
    }

    /// Replace the projected conversation statistics.
    pub fn update_snapshot(&mut self, snapshot: &StatsSnapshot, now: f64) {
        self.turns = snapshot.turns.clone();
        self.step_count = snapshot.step_count;
        self.now = now;
        if !self.initialized_scroll && !self.turns.is_empty() {
            self.initialized_scroll = true;
            self.scroll.scroll_to_bottom();
        }
    }

    /// Replace the typed whole-log projections after a registry change.
    pub fn update_projection_values(&mut self, values: StatsProjectionValues) {
        self.projection_values = values;
    }

    /// Read one consistent projection-registry cut into the table.
    pub fn update_projection_snapshot(&mut self, snapshot: &ProjectionSnapshot) {
        self.update_projection_values(StatsProjectionValues::from_projection_snapshot(snapshot));
    }

    /// Install the host image cache resolver.
    pub fn set_image_loader(&mut self, loader: Option<LoadImage>) {
        self.image_loader = loader;
    }

    /// Install the older-history loader and cancellation hook of the conversation binding.
    pub fn set_history_loader(
        &mut self,
        load_older: Option<LoadOlder>,
        cancel: Option<Arc<dyn Fn() + Send + Sync>>,
    ) {
        self.load_older = load_older;
        self.cancel = cancel;
    }

    /// Request one older page, preserving the oracle's loading/exhausted/retry states.
    pub fn request_older(&mut self, cx: &mut Context<Self>) {
        if self.loading_older || self.older_exhausted || self.turns.is_empty() {
            return;
        }
        let Some(load_older) = self.load_older.clone() else {
            return;
        };
        self.loading_older = true;
        self.older_failed = false;
        let before = PendingPrepend {
            position: ScrollPosition::from(&self.scroll),
            first_turn: self.turns.first().map(|turn| turn.turn),
        };
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = load_older().await;
            let _ = view.update(cx, |this, cx| {
                this.loading_older = false;
                match result {
                    Ok(LoadOlderResult::Grew) => this.pending_prepend = Some(before),
                    Ok(LoadOlderResult::Exhausted) => {
                        this.pending_prepend = None;
                        this.older_exhausted = true;
                    }
                    Ok(LoadOlderResult::Retry) => this.pending_prepend = None,
                    Err(()) => {
                        this.pending_prepend = None;
                        this.older_failed = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn latest_turn(&self) -> Option<u64> {
        self.turns.last().map(|turn| turn.turn)
    }

    fn turn_open(&self, turn: u64) -> bool {
        self.state
            .open_turns
            .get(&turn)
            .copied()
            .unwrap_or_else(|| default_turn_open(self.state.mode, turn, self.latest_turn()))
    }

    /// Start or restart one preview-image load without opening the lightbox.
    fn ensure_image_loaded(&mut self, attachment_id: &str, force: bool, cx: &mut Context<Self>) {
        if !force
            && matches!(
                self.image_states.get(attachment_id),
                Some(super::model::ImageLoad::Loading | super::model::ImageLoad::Ready { .. })
            )
        {
            return;
        }
        let Some(attachment) = self.find_attachment(attachment_id) else {
            return;
        };
        let Some(loader) = self.image_loader.clone() else {
            self.image_states
                .insert(attachment_id.to_owned(), super::model::ImageLoad::Failed);
            cx.notify();
            return;
        };
        self.image_states
            .insert(attachment_id.to_owned(), super::model::ImageLoad::Loading);
        let attachment_id = attachment_id.to_owned();
        cx.spawn(async move |view, cx| {
            let result = loader(attachment).await;
            let _ = view.update(cx, |this, cx| {
                this.image_states.insert(
                    attachment_id.clone(),
                    match result {
                        Ok(src) => super::model::ImageLoad::Ready { src },
                        Err(()) => super::model::ImageLoad::Failed,
                    },
                );
                cx.notify();
            });
        })
        .detach();
    }

    fn open_hover_card(&mut self, key: &str, delay_ms: u64, cx: &mut Context<Self>) {
        let epoch = self.hover_generations.get(key).copied().unwrap_or(0) + 1;
        self.hover_generations.insert(key.to_owned(), epoch);
        let key = key.to_owned();
        cx.spawn(async move |view, cx| {
            Timer::after(Duration::from_millis(delay_ms)).await;
            let _ = view.update(cx, |this, cx| {
                if this.hover_generations.get(&key).copied() == Some(epoch) {
                    this.open_hover_cards.insert(key.clone());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn close_hover_card(&mut self, key: &str, cx: &mut Context<Self>) {
        let epoch = self.hover_generations.get(key).copied().unwrap_or(0) + 1;
        self.hover_generations.insert(key.to_owned(), epoch);
        if self.open_hover_cards.remove(key) {
            cx.notify();
        }
    }

    fn find_attachment(&self, attachment_id: &str) -> Option<ImageAttachmentRef> {
        self.turns
            .iter()
            .flat_map(|turn| turn.prompt_images.iter())
            .find(|attachment| attachment.attachment_id == attachment_id)
            .cloned()
    }

    fn has_running_rows(&self) -> bool {
        self.turns.iter().any(|turn| {
            is_time_running(&TimeState::from(turn))
                || turn
                    .steps
                    .iter()
                    .any(|step| is_time_running(&TimeState::from(step)))
        })
    }

    fn all_turns_open(&self) -> bool {
        !self.turns.is_empty() && self.turns.iter().all(|turn| self.turn_open(turn.turn))
    }

    /// Apply one semantic row action. This is the native equivalent of the
    /// oracle's click handlers; buttons that call `stopPropagation` in the
    /// oracle carry that fact in the semantic tree and are only attached to
    /// their own element here.
    pub fn apply_action(&mut self, action: &UiAction, cx: &mut Context<Self>) {
        let latest_turn = self.latest_turn();
        let all_turns_open = self.all_turns_open();
        if reduce_view_action(&mut self.state, action, latest_turn, all_turns_open) {
            cx.notify();
            return;
        }
        match action {
            UiAction::Copy { key, value } => {
                cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                let epoch = self.copy_states.get(key).map_or(0, |(_, epoch)| *epoch) + 1;
                self.copy_states
                    .insert(key.clone(), (CopyStatus::Copied, epoch));
                let key = key.clone();
                cx.spawn(async move |view, cx| {
                    Timer::after(Duration::from_millis(COPY_FEEDBACK_MS)).await;
                    let _ = view.update(cx, |this, cx| {
                        if this.copy_states.get(&key).map(|(_, epoch)| *epoch) == Some(epoch) {
                            this.copy_states
                                .insert(key.clone(), (CopyStatus::Idle, epoch));
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            UiAction::OpenImage {
                attachment_id,
                index,
                count,
            } => {
                let Some(attachment) = self.find_attachment(attachment_id) else {
                    return;
                };
                if let Some(super::model::ImageLoad::Ready { src }) =
                    self.image_states.get(attachment_id)
                {
                    let alt =
                        super::logic::image_name(&attachment, *index, *count, &self.translator);
                    self.lightbox = Some(LightboxImage {
                        src: src.clone(),
                        alt,
                    });
                    cx.notify();
                    return;
                }
                let Some(loader) = self.image_loader.clone() else {
                    self.image_states
                        .insert(attachment_id.clone(), super::model::ImageLoad::Failed);
                    cx.notify();
                    return;
                };
                self.image_states
                    .insert(attachment_id.clone(), super::model::ImageLoad::Loading);
                let attachment_id = attachment_id.clone();
                let alt = super::logic::image_name(&attachment, *index, *count, &self.translator);
                cx.spawn(async move |view, cx| {
                    let result = loader(attachment).await;
                    let _ = view.update(cx, |this, cx| {
                        match result {
                            Ok(src) => {
                                this.image_states.insert(
                                    attachment_id.clone(),
                                    super::model::ImageLoad::Ready { src: src.clone() },
                                );
                                this.lightbox = Some(LightboxImage { src, alt });
                            }
                            Err(()) => {
                                this.image_states
                                    .insert(attachment_id.clone(), super::model::ImageLoad::Failed);
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            UiAction::RetryImage { attachment_id } => {
                self.ensure_image_loaded(attachment_id, true, cx);
            }
            UiAction::CloseLightbox => self.lightbox = None,
            UiAction::LoadOlder => self.request_older(cx),
            UiAction::ToggleTurn { .. }
            | UiAction::ToggleStepDetail { .. }
            | UiAction::StepControl { .. }
            | UiAction::ToggleRaw { .. }
            | UiAction::ToggleAllTurns
            | UiAction::SetShowTotals(_)
            | UiAction::SetShowEvents(_)
            | UiAction::SetShowContextDelta(_)
            | UiAction::SetContextMode(_)
            | UiAction::Activate => {}
        }
        cx.notify();
    }
}

impl Drop for StatsRowsView {
    fn drop(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel();
        }
    }
}

struct StatsTooltip(SharedString);

impl Render for StatsTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        div()
            .rounded(px(8.0))
            .max_w(px(360.0))
            .px(px(8.0))
            .py(px(4.0))
            .text_size(px(12.0))
            .bg(palette.alias_tooltip_bg)
            .text_color(palette.alias_tooltip_label)
            .child(self.0.clone())
    }
}

fn stats_tooltip(
    text: &str,
) -> impl Fn(&mut Window, &mut App) -> dsh_ui_prelude::gpui::AnyView + use<> {
    let text = SharedString::from(text.to_owned());
    move |_, cx| cx.new(|_| StatsTooltip(text.clone())).into()
}

fn column_key(column: NumericColumn) -> &'static str {
    match column {
        NumericColumn::Context => "context",
        NumericColumn::Output => "output",
        NumericColumn::Cache => "cache",
        NumericColumn::Ttft => "ttft",
        NumericColumn::Model => "model",
        NumericColumn::Tps => "tps",
        NumericColumn::Tool => "tool",
    }
}

fn action_control(
    base: Div,
    id: String,
    action: UiAction,
    cx: &mut Context<StatsRowsView>,
) -> AnyElement {
    let mouse_action = action.clone();
    let key_action = action;
    base.id(SharedString::from(id))
        .cursor_pointer()
        .focusable()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, _event, _window, cx| {
                cx.stop_propagation();
                view.apply_action(&mouse_action, cx);
            }),
        )
        .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                window.prevent_default();
                cx.stop_propagation();
                view.apply_action(&key_action, cx);
            }
        }))
        .into_any_element()
}

fn stats_switch(
    id: &str,
    checked: bool,
    action: UiAction,
    cx: &mut Context<StatsRowsView>,
) -> AnyElement {
    let palette = cx.theme().palette;
    let body = div()
        .flex()
        .flex_none()
        .items_center()
        .w(px(36.0))
        .h(px(20.0))
        .px(px(2.0))
        .rounded_full()
        .bg(if checked {
            palette.alias_brand_primary
        } else {
            palette.alias_border_l3
        })
        .when(checked, |element| element.justify_end())
        .child(div().size(px(16.0)).rounded_full().bg(if checked {
            palette.alias_label_primary_foreground
        } else {
            palette.alias_switch_thumb
        }));
    action_control(body, id.to_owned(), action, cx)
}

fn table_button_control(
    id: &str,
    caption: String,
    enabled: bool,
    action: UiAction,
    cx: &mut Context<StatsRowsView>,
) -> AnyElement {
    let palette = cx.theme().palette;
    let body = div()
        .flex_none()
        .px(px(10.0))
        .py(px(4.0))
        .border(px(0.5))
        .border_color(palette.alias_border_l1)
        .rounded(px(6.0))
        .bg(if enabled {
            palette.alias_bg_layer_2
        } else {
            palette.alias_bg_layer_1
        })
        .text_color(if enabled {
            palette.alias_label_primary
        } else {
            palette.alias_label_secondary
        })
        .child(SharedString::from(caption));
    if enabled {
        action_control(body, id.to_owned(), action, cx)
    } else {
        body.opacity(0.55).into_any_element()
    }
}

fn segmented_button(
    id: &str,
    caption: String,
    active: bool,
    action: UiAction,
    cx: &mut Context<StatsRowsView>,
) -> AnyElement {
    let palette = cx.theme().palette;
    let body = div()
        .flex_none()
        .h(px(24.0))
        .px(px(8.0))
        .border(px(0.5))
        .border_color(if active {
            palette.alias_state_business_primary
        } else {
            palette.alias_border_l2
        })
        .rounded(px(4.0))
        .bg(if active {
            palette.alias_bg_layer_2
        } else {
            palette.alias_bg_layer_1
        })
        .text_size(px(11.0))
        .text_color(if active {
            palette.alias_label_primary
        } else {
            palette.alias_label_secondary
        })
        .child(SharedString::from(caption));
    action_control(body, id.to_owned(), action, cx)
}

fn header_cell(caption: String, title: String, column: usize, left: bool, cx: &App) -> AnyElement {
    let palette = cx.theme().palette;
    let mut cell = div()
        .flex_none()
        .w(relative(column_width(column)))
        .px(px(8.0))
        .py(px(7.0))
        .overflow_hidden()
        .text_size(px(11.0))
        .font_weight(dsh_ui_prelude::gpui::FontWeight::SEMIBOLD)
        .text_color(palette.alias_label_secondary)
        .whitespace_nowrap()
        .child(SharedString::from(caption));
    if !left {
        cell = cell.text_right();
    }
    cell.id(SharedString::from(format!("stats-header-{column}")))
        .tooltip(stats_tooltip(&title))
        .into_any_element()
}

fn system_time_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |duration| duration.as_secs_f64() * 1_000.0)
}

fn flattened(children: &[UiNode]) -> Vec<&UiNode> {
    let mut out = Vec::new();
    fn walk<'a>(node: &'a UiNode, out: &mut Vec<&'a UiNode>) {
        match node {
            UiNode::Fragment(children) => {
                for child in children {
                    walk(child, out);
                }
            }
            other => out.push(other),
        }
    }
    for child in children {
        walk(child, &mut out);
    }
    out
}

fn node_text(node: &UiNode) -> String {
    node.plain_text()
}

fn image_attachment_id(element: &UiElement) -> Option<String> {
    if element.tag == UiTag::Img
        && let Some((_, id)) = element
            .data
            .iter()
            .find(|(name, _)| name == "attachment-id")
    {
        return Some(id.clone());
    }
    element.children.iter().find_map(|child| match child {
        UiNode::Element(child) => image_attachment_id(child),
        UiNode::Fragment(children) => children.iter().find_map(|child| match child {
            UiNode::Element(child) => image_attachment_id(child),
            _ => None,
        }),
        UiNode::Text(_) => None,
    })
}

fn collect_image_ids(node: &UiNode, out: &mut Vec<String>) {
    match node {
        UiNode::Text(_) => {}
        UiNode::Element(element) => {
            if element.tag == UiTag::Img
                && let Some((_, id)) = element
                    .data
                    .iter()
                    .find(|(name, _)| name == "attachment-id")
            {
                out.push(id.clone());
            }
            for child in &element.children {
                collect_image_ids(child, out);
            }
        }
        UiNode::Fragment(children) => {
            for child in children {
                collect_image_ids(child, out);
            }
        }
    }
}

fn image_thumb_status(
    attachment_id: &str,
    failed: bool,
    translator: &StatsTranslate,
    cx: &mut Context<StatsRowsView>,
) -> AnyElement {
    let palette = cx.theme().palette;
    let no_params = BTreeMap::new();
    let mut status = div()
        .flex()
        .flex_none()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .w(px(76.0))
        .min_h(px(76.0))
        .p(px(4.0))
        .border(px(0.5))
        .border_color(palette.alias_border_l2)
        .rounded(px(4.0))
        .text_size(px(11.0))
        .text_align(dsh_ui_prelude::gpui::TextAlign::Center)
        .text_color(if failed {
            palette.alias_state_error_primary
        } else {
            palette.alias_label_secondary
        })
        .child(SharedString::from(tr(
            translator,
            if failed {
                "imagePreview.failed"
            } else {
                "imagePreview.loading"
            },
            &no_params,
        )));
    if failed {
        let retry = div()
            .flex_none()
            .px(px(6.0))
            .py(px(2.0))
            .border(px(0.5))
            .border_color(palette.alias_border_l1)
            .rounded(px(4.0))
            .child(SharedString::from(tr(
                translator,
                "imagePreview.retry",
                &no_params,
            )));
        status = status.child(action_control(
            retry,
            format!("stats-image-retry-{attachment_id}"),
            UiAction::RetryImage {
                attachment_id: attachment_id.to_owned(),
            },
            cx,
        ));
    }
    status.into_any_element()
}

fn tone_color(element: &UiElement, cx: &App) -> Option<dsh_ui_prelude::gpui::Rgba> {
    let palette = cx.theme().palette;
    element.classes.iter().find_map(|class| {
        Some(match class.as_str() {
            "tone0" => palette.alias_state_business_primary,
            "tone1" => palette.alias_state_success_primary,
            "tone2" => palette.alias_state_warn_primary,
            "tone3" => palette.alias_state_error_secondary,
            "tone4" => palette.alias_brand_primary_new_colorprimary_new_color,
            "tone5" => palette.alias_state_success_secondary,
            "tone6" => palette.alias_state_warn_label,
            "tone7" => palette.alias_label_caption,
            _ => return None,
        })
    })
}

fn column_width(column: usize) -> f32 {
    match column {
        1 => 0.13,
        2 => 0.15,
        3 => 0.135,
        4 => 0.055,
        5 => 0.055,
        6 => 0.065,
        7 => 0.06,
        8 => 0.06,
        9 => 0.075,
        10 => 0.06,
        11 => 0.155,
        _ => 0.0,
    }
}

fn apply_class_style(
    mut element: Div,
    semantic: &UiElement,
    column: Option<usize>,
    cx: &App,
) -> Div {
    let palette = cx.theme().palette;
    element = element
        .text_size(px(12.0))
        .text_color(palette.alias_label_primary);
    match semantic.tag {
        UiTag::Tr => {
            element = element.flex().w_full().flex_none();
        }
        UiTag::Td => {
            element = element.flex().items_center().overflow_hidden().flex_none();
            if let Some(column) = column {
                element = element.w(relative(column_width(column)));
            }
        }
        UiTag::Pre => {
            element = element
                .flex()
                .flex_col()
                .p(px(6.0))
                .max_h(px(320.0))
                .font_family(cx.theme().typography.code_family.clone())
                .text_size(px(12.0))
                .line_height(px(18.0));
        }
        UiTag::Button => {
            element = element.flex_none().cursor_pointer();
        }
        _ => {}
    }

    for class in &semantic.classes {
        element = match class.as_str() {
            "turnRow" | "stepRowClickable" => element.cursor_pointer(),
            "stepRowError" => element.bg(dsh_ui_prelude::gpui::Rgba {
                r: palette.alias_state_error_primary.r,
                g: palette.alias_state_error_primary.g,
                b: palette.alias_state_error_primary.b,
                a: 0.08,
            }),
            "turnCell" => element
                .px(px(8.0))
                .py(px(6.0))
                .border_t(px(0.5))
                .border_b(px(0.5))
                .border_color(palette.alias_border_l1)
                .font_weight(dsh_ui_prelude::gpui::FontWeight::SEMIBOLD)
                .whitespace_nowrap(),
            "turnMetric" | "turnDid" | "promptCellTurn" => element
                .px(px(8.0))
                .py(px(6.0))
                .border_t(px(0.5))
                .border_b(px(0.5))
                .border_color(palette.alias_border_l1)
                .whitespace_nowrap(),
            "stepCell" => element
                .h(px(30.0))
                .pl(px(22.0))
                .pr(px(8.0))
                .border_b(px(0.5))
                .border_color(palette.alias_border_l1)
                .text_color(palette.alias_label_secondary)
                .whitespace_nowrap(),
            "stepMetric" | "stepDid" | "promptCell" => element
                .h(px(30.0))
                .px(px(8.0))
                .border_b(px(0.5))
                .border_color(palette.alias_border_l1)
                .whitespace_nowrap(),
            "stepWhen" | "rowTagWhen" => element
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_color(palette.alias_label_secondary),
            "stepClock" => element.text_color(palette.alias_label_primary),
            "stepGap" | "detailHint" | "blockMeta" | "blockSub" => element
                .text_size(px(11.0))
                .text_color(palette.alias_label_tertiary),
            "turnClock" | "answerPreview" | "didSep" => {
                element.text_color(palette.alias_label_tertiary)
            }
            "stateRunning" | "timeRunning" => {
                element.text_color(palette.alias_state_business_primary)
            }
            "stateWarn" | "partialHint" => element.text_color(palette.alias_state_warn_primary),
            "stateMuted" | "didHint" | "pillMuted" | "totalsMeta" => {
                element.text_color(palette.alias_label_secondary)
            }
            "promptClip" => element.flex().items_center().gap(px(4.0)).min_w(px(0.0)),
            "promptText" => element
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_color(palette.alias_label_primary),
            "triggerPill" | "imagePill" => element
                .px(px(4.0))
                .border(px(0.5))
                .border_color(palette.alias_border_l2)
                .rounded(px(4.0))
                .text_size(px(11.0))
                .text_color(palette.alias_label_secondary),
            "imagePreview" => element.flex().flex_wrap().gap(px(6.0)).max_w(px(284.0)),
            "imageThumb" => element
                .w(px(76.0))
                .h(px(76.0))
                .border(px(0.5))
                .border_color(palette.alias_border_l2)
                .rounded(px(4.0))
                .bg(palette.alias_bg_layer_2)
                .overflow_hidden(),
            "didClip" => element
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .max_w(px(380.0)),
            "countBadge" | "pill" => element
                .h(px(19.0))
                .px(px(5.0))
                .border(px(0.5))
                .border_color(palette.alias_border_l2)
                .rounded(px(2.0))
                .bg(palette.alias_bg_layer_2)
                .text_size(px(10.0))
                .font_weight(dsh_ui_prelude::gpui::FontWeight::SEMIBOLD),
            "failPill" => element
                .h(px(19.0))
                .mr(px(6.0))
                .px(px(6.0))
                .rounded(px(2.0))
                .bg(palette.alias_state_error_primary)
                .text_color(palette.alias_bg_base)
                .text_size(px(10.0))
                .font_weight(dsh_ui_prelude::gpui::FontWeight::SEMIBOLD),
            "pills" => element
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .max_w(px(380.0)),
            "dot" => element
                .w(px(6.0))
                .h(px(6.0))
                .rounded(px(3.0))
                .bg(tone_color(semantic, cx).unwrap_or(palette.alias_label_secondary)),
            "mix" => element
                .flex()
                .h(px(4.0))
                .max_w(px(380.0))
                .mt(px(5.0))
                .rounded(px(2.0))
                .bg(palette.alias_bg_layer_2)
                .overflow_hidden(),
            "mixSegment" => element
                .h_full()
                .bg(tone_color(semantic, cx).unwrap_or(palette.alias_label_secondary)),
            "toolName" => element
                .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
                .text_color(tone_color(semantic, cx).unwrap_or(palette.alias_label_secondary)),
            "added" | "diffAdd" | "deltaUp" => {
                element.text_color(palette.alias_state_success_primary)
            }
            "removed" | "diffDel" | "deltaDown" => {
                element.text_color(palette.alias_state_error_primary)
            }
            "num" | "numDelta" => element.min_w(px(62.0)),
            "timeWrap" => element.flex().items_center().gap(px(8.0)).w_full(),
            "barTurn" => element
                .flex_1()
                .min_w(px(40.0))
                .h(px(14.0))
                .border(px(0.5))
                .border_color(palette.alias_border_l2)
                .rounded(px(2.0))
                .bg(palette.alias_bg_layer_2)
                .overflow_hidden(),
            "barStep" => element
                .flex_1()
                .min_w(px(32.0))
                .h(px(6.0))
                .rounded(px(2.0))
                .bg(palette.alias_bg_layer_2)
                .overflow_hidden(),
            "barFill" => element.flex().h_full(),
            "barTtft" => element
                .bg(palette.alias_state_business_primary)
                .opacity(0.5),
            "barDecode" => element.bg(palette.alias_state_business_primary),
            "barTool" => element.bg(palette.alias_state_warn_primary),
            "barRest" => element.bg(palette.alias_label_caption),
            "timeValue" => element.min_w(px(58.0)),
            "moreCell" => element
                .w_full()
                .px(px(8.0))
                .pt(px(2.0))
                .pb(px(8.0))
                .text_size(px(11.0))
                .text_color(palette.alias_label_secondary),
            "chip" | "chipOn" => element
                .h(px(19.0))
                .mr(px(8.0))
                .px(px(6.0))
                .border(px(0.5))
                .border_color(if class.as_str() == "chipOn" {
                    palette.alias_state_business_primary
                } else {
                    palette.alias_border_l2
                })
                .rounded(px(2.0))
                .bg(palette.alias_bg_layer_2)
                .text_size(px(10.0)),
            "detailCell" => element
                .w_full()
                .flex()
                .flex_col()
                .items_start()
                .pl(px(22.0))
                .pr(px(8.0))
                .py(px(6.0))
                .border_b(px(0.5))
                .border_color(palette.alias_border_l1)
                .text_size(px(13.0)),
            "answerSection" => element.flex().flex_col().w_full().mb(px(10.0)),
            "answerBody" => element
                .w_full()
                .max_h(px(420.0))
                .p(px(8.0))
                .rounded(px(6.0))
                .bg(palette.alias_bg_layer_2),
            "detailHead" => element
                .flex()
                .items_center()
                .gap(px(6.0))
                .mt(px(2.0))
                .mb(px(8.0))
                .w_full(),
            "detailTitle" => element.font_weight(dsh_ui_prelude::gpui::FontWeight::SEMIBOLD),
            "detailActions" => element.flex().items_center().gap(px(6.0)).ml_auto(),
            "block" => element
                .flex()
                .flex_col()
                .w_full()
                .mb(px(10.0))
                .border(px(0.5))
                .border_color(palette.alias_border_l2)
                .rounded(px(6.0))
                .overflow_hidden(),
            "blockHead" => element
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(26.0))
                .px(px(8.0))
                .bg(palette.alias_bg_layer_2),
            "blockHint" => element
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_color(palette.alias_label_secondary),
            "blockEmpty" => element
                .block()
                .px(px(8.0))
                .py(px(6.0))
                .text_size(px(11.0))
                .text_color(palette.alias_label_secondary),
            "copy" => element
                .h(px(18.0))
                .ml_auto()
                .px(px(8.0))
                .border(px(0.5))
                .border_color(palette.alias_border_l2)
                .rounded(px(4.0))
                .text_size(px(11.0))
                .text_color(palette.alias_label_secondary),
            "codeLine" => element.flex_none(),
            "codeWrap" => element,
            "totalsRow" => element.bg(palette.alias_bg_layer_1),
            "totalsLabel" => element.font_weight(dsh_ui_prelude::gpui::FontWeight::SEMIBOLD),
            "button" => element
                .px(px(10.0))
                .py(px(4.0))
                .border(px(0.5))
                .border_color(palette.alias_border_l1)
                .rounded(px(6.0))
                .bg(palette.alias_bg_layer_2),
            "buttonOff" => element
                .px(px(10.0))
                .py(px(4.0))
                .border(px(0.5))
                .border_color(palette.alias_border_l1)
                .rounded(px(6.0))
                .text_color(palette.alias_label_secondary),
            _ => element,
        };
    }

    if let Some(grow) = semantic.flex_grow {
        // GPUI exposes boolean flex-grow rather than CSS's numeric grow factor.
        // Width shares for proportional groups are applied by the parent where
        // the sum is known; this fallback preserves nonzero growth.
        let _ = grow;
        element = element.flex_grow();
    }
    if let Some(percent) = semantic.width_percent {
        element = element.w(relative((percent.max(0).min(100) as f32) / 100.0));
    }
    element
}

impl StatsRowsView {
    fn render_hover_card(
        &mut self,
        element: &UiElement,
        cx: &mut Context<Self>,
        counter: &mut usize,
    ) -> AnyElement {
        let key = element
            .key
            .clone()
            .unwrap_or_else(|| format!("image-hover-{}", *counter));
        let delay = element
            .data
            .iter()
            .find(|(name, _)| name == "open-delay-ms")
            .and_then(|(_, value)| value.parse::<u64>().ok())
            .unwrap_or(IMAGE_PREVIEW_DELAY_MS);
        let open = self.open_hover_cards.contains(&key);
        let anchor_node = element.children.first();
        let preview_node = element.children.get(1);
        if open && let Some(preview_node) = preview_node {
            let mut ids = Vec::new();
            collect_image_ids(preview_node, &mut ids);
            for id in ids {
                self.ensure_image_loaded(&id, false, cx);
            }
        }
        let anchor = anchor_node
            .map(|node| self.render_node(node, cx, counter, None, None))
            .unwrap_or_else(|| div().into_any_element());
        let mut root = div()
            .id(SharedString::from(format!("{}:host", key)))
            .relative()
            .flex_none()
            .child(anchor);
        if open && let Some(preview_node) = preview_node {
            let preview = self.render_node(preview_node, cx, counter, None, None);
            let palette = cx.theme().palette;
            root = root.child(
                div()
                    .absolute()
                    .left(px(0.0))
                    .top(px(28.0))
                    .occlude()
                    .rounded(px(6.0))
                    .border(px(0.5))
                    .border_color(palette.alias_border_l1)
                    .bg(palette.alias_bg_layer_1)
                    .p(px(6.0))
                    .shadow(cx.theme().elevation_panel(palette.alias_border_l1))
                    .child(preview),
            );
        }
        let enter_key = key.clone();
        let leave_key = key;
        root.on_hover(cx.listener(move |view, hovered, _window, cx| {
            if *hovered {
                view.open_hover_card(&enter_key, delay, cx);
            } else {
                view.close_hover_card(&leave_key, cx);
            }
        }))
        .into_any_element()
    }

    fn render_node(
        &mut self,
        node: &UiNode,
        cx: &mut Context<Self>,
        counter: &mut usize,
        column: Option<usize>,
        grow_share: Option<f32>,
    ) -> AnyElement {
        match node {
            UiNode::Text(text) => div()
                .flex_none()
                .child(SharedString::from(text.clone()))
                .into_any_element(),
            UiNode::Fragment(children) => {
                let rendered = children
                    .iter()
                    .map(|child| self.render_node(child, cx, counter, None, None))
                    .collect::<Vec<_>>();
                div()
                    .flex()
                    .flex_col()
                    .children(rendered)
                    .into_any_element()
            }
            UiNode::Element(element) => {
                self.render_element(element, cx, counter, column, grow_share)
            }
        }
    }

    fn render_element(
        &mut self,
        element: &UiElement,
        cx: &mut Context<Self>,
        counter: &mut usize,
        column: Option<usize>,
        grow_share: Option<f32>,
    ) -> AnyElement {
        if element.tag == UiTag::HoverCard {
            return self.render_hover_card(element, cx, counter);
        }
        if element.tag == UiTag::Button
            && element.classes.iter().any(|class| class == "imageThumb")
            && let Some(attachment_id) = image_attachment_id(element)
        {
            let ready = matches!(
                self.image_states.get(&attachment_id),
                Some(super::model::ImageLoad::Ready { .. })
            );
            if !ready {
                let failed = matches!(
                    self.image_states.get(&attachment_id),
                    Some(super::model::ImageLoad::Failed)
                );
                return image_thumb_status(&attachment_id, failed, &self.translator, cx);
            }
        }
        if element.tag == UiTag::Img {
            let loaded_src = element
                .data
                .iter()
                .find(|(name, _)| name == "attachment-id")
                .and_then(|(_, id)| self.image_states.get(id))
                .and_then(|state| match state {
                    super::model::ImageLoad::Ready { src } => Some(src.clone()),
                    _ => None,
                });
            if let Some(src) = element
                .src
                .as_ref()
                .filter(|src| !src.is_empty())
                .cloned()
                .or(loaded_src)
            {
                return img(SharedString::from(src))
                    .size_full()
                    .object_fit(dsh_ui_prelude::gpui::ObjectFit::Cover)
                    .into_any_element();
            }
            return div()
                .size_full()
                .bg(cx.theme().palette.alias_bg_layer_2)
                .into_any_element();
        }

        let children = flattened(&element.children);
        let grow_total = if element.flex_grow.is_none() {
            children
                .iter()
                .filter_map(|child| match child {
                    UiNode::Element(child) => child.flex_grow,
                    _ => None,
                })
                .sum::<f64>()
        } else {
            0.0
        };
        let is_row = element.tag == UiTag::Tr;
        let mut rendered = Vec::new();
        for (index, child) in children.iter().enumerate() {
            let child_column = is_row.then_some(index + 1);
            let child_share = match child {
                UiNode::Element(child) if child.flex_grow.is_some() && grow_total > 0.0 => {
                    Some((child.flex_grow.unwrap_or(0.0) / grow_total) as f32)
                }
                _ => None,
            };
            rendered.push(self.render_node(child, cx, counter, child_column, child_share));
        }

        let mut base = apply_class_style(div(), element, column, cx);
        if let Some(share) = grow_share {
            base = base.w(relative(share.clamp(0.0, 1.0))).flex_none();
        }
        if matches!(element.tag, UiTag::HoverCard | UiTag::ImageLightbox) {
            base = base.flex().items_center();
        }
        let copy_label = element.action.as_ref().and_then(|action| match action {
            UiAction::Copy { key, .. } => Some(
                self.copy_states
                    .get(key)
                    .map_or(CopyStatus::Idle, |(status, _)| *status)
                    .label(&self.translator),
            ),
            UiAction::OpenImage { attachment_id, .. }
                if element.classes.iter().any(|class| class == "imagePill") =>
            {
                let no_params = BTreeMap::new();
                match self.image_states.get(attachment_id) {
                    Some(super::model::ImageLoad::Loading) => {
                        Some(tr(&self.translator, "imagePreview.loading", &no_params))
                    }
                    Some(super::model::ImageLoad::Failed) => {
                        Some(tr(&self.translator, "imagePreview.failed", &no_params))
                    }
                    _ => None,
                }
            }
            _ => None,
        });
        if element.tag == UiTag::Markdown {
            base = base.child(SharedString::from(
                element.children.iter().map(node_text).collect::<String>(),
            ));
        } else if let Some(label) = copy_label {
            base = base.child(SharedString::from(label));
        } else {
            base = base.children(rendered);
        }
        *counter += 1;
        let id = element
            .key
            .clone()
            .unwrap_or_else(|| format!("stats-node-{}", *counter));
        let mut interactive = base.id(SharedString::from(format!("{}:{}", id, *counter)));
        if element.tag == UiTag::Pre || element.classes.iter().any(|class| class == "answerBody") {
            interactive = interactive.overflow_y_scroll();
        }
        if let Some(action) = &element.action {
            if !element.disabled {
                let mouse_action = action.clone();
                let key_action = action.clone();
                let stop_propagation = element.stop_propagation;
                interactive = interactive
                    .focusable()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |view, _event, _window, cx| {
                            if stop_propagation {
                                cx.stop_propagation();
                            }
                            view.apply_action(&mouse_action, cx);
                        }),
                    )
                    .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            window.prevent_default();
                            cx.stop_propagation();
                            view.apply_action(&key_action, cx);
                        }
                    }));
            }
        }
        if let Some(title) = element.title.as_ref().filter(|title| !title.is_empty()) {
            interactive = interactive.tooltip(stats_tooltip(title));
        }
        interactive.into_any_element()
    }
}

impl Render for StatsRowsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        if self.has_running_rows() && !self.running_timer_armed {
            self.running_timer_armed = true;
            cx.spawn(async move |view, cx| {
                Timer::after(Duration::from_secs(1)).await;
                let _ = view.update(cx, |this, cx| {
                    this.running_timer_armed = false;
                    if this.has_running_rows() {
                        this.now = system_time_ms();
                        cx.notify();
                    }
                });
            })
            .detach();
        }

        if self.initialized_scroll && !self.auto_loaded && !self.turns.is_empty() {
            self.auto_loaded = true;
            cx.on_next_frame(window, |this, _window, cx| {
                if this.scroll.bounds().size.height > px(0.0) {
                    this.request_older(cx);
                }
            });
        }
        if let Some(pending) = self.pending_prepend
            && self.turns.first().map(|turn| turn.turn) != pending.first_turn
        {
            self.pending_prepend = None;
            cx.on_next_frame(window, move |this, _window, _cx| {
                let anchor_delta = this.scroll.max_offset().height - pending.position.bottom;
                ScrollFollow::new(false, px(0.0)).restore(
                    &this.scroll,
                    pending.position,
                    anchor_delta,
                );
            });
        }

        let full_totals = if self.state.show_totals {
            self.projection_values.totals()
        } else {
            None
        };
        let totals = if self.state.show_totals && !self.turns.is_empty() {
            let window_totals = aggregate_totals(&self.turns);
            let totals = full_totals.clone().unwrap_or(window_totals);
            Some((totals, full_totals.is_some()))
        } else {
            None
        };
        let scale_turns = if self.visible_turns.is_empty() {
            self.turns.iter().collect::<Vec<_>>()
        } else {
            self.turns
                .iter()
                .filter(|turn| self.visible_turns.contains(&turn.turn))
                .collect::<Vec<_>>()
        };
        let rows = semantic_rows(
            &self.turns,
            &scale_turns,
            &self.state,
            &self.translator,
            self.now,
            totals.as_ref().map(|(totals, full)| (totals, *full)),
        );

        let turn_row_positions = rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                let UiNode::Element(element) = row else {
                    return None;
                };
                element
                    .data
                    .iter()
                    .find(|(name, _)| name == "turn")
                    .and_then(|(_, value)| value.parse::<u64>().ok())
                    .map(|turn| (index, turn))
            })
            .collect::<Vec<_>>();
        let mut counter = 0usize;
        let rendered = rows
            .iter()
            .map(|row| self.render_node(row, cx, &mut counter, None, None))
            .collect::<Vec<_>>();

        let no_params = BTreeMap::new();
        let mut header_cells = vec![
            header_cell(
                tr(&self.translator, "column.scope", &no_params),
                tr(&self.translator, "column.scope.title", &no_params),
                1,
                true,
                cx,
            ),
            header_cell(
                tr(&self.translator, "column.prompt", &no_params),
                tr(&self.translator, "column.prompt.title", &no_params),
                2,
                true,
                cx,
            ),
            header_cell(
                tr(&self.translator, "column.did", &no_params),
                tr(&self.translator, "column.did.title", &no_params),
                3,
                true,
                cx,
            ),
        ];
        for (offset, column) in COLUMNS.iter().enumerate() {
            let key = column_key(*column);
            header_cells.push(header_cell(
                tr(&self.translator, &format!("column.{key}"), &no_params),
                tr(&self.translator, &format!("column.{key}.title"), &no_params),
                offset + 4,
                false,
                cx,
            ));
        }
        header_cells.push(header_cell(
            tr(&self.translator, "column.time", &no_params),
            tr(&self.translator, "column.time.title", &no_params),
            11,
            false,
            cx,
        ));
        let header = div()
            .flex()
            .w_full()
            .flex_none()
            .border_b(px(0.5))
            .border_color(palette.alias_border_l1)
            .bg(palette.alias_bg_layer_1)
            .children(header_cells);

        let older = if self.loading_older {
            div()
                .flex_none()
                .px(px(8.0))
                .py(px(6.0))
                .text_size(px(11.0))
                .text_color(palette.alias_label_secondary)
                .child(SharedString::from(tr(
                    &self.translator,
                    "loadOlder.loading",
                    &no_params,
                )))
                .into_any_element()
        } else if self.older_exhausted {
            div()
                .flex_none()
                .px(px(8.0))
                .py(px(6.0))
                .text_size(px(11.0))
                .text_color(palette.alias_label_secondary)
                .child(SharedString::from(tr(
                    &self.translator,
                    "loadOlder.done",
                    &no_params,
                )))
                .into_any_element()
        } else {
            table_button_control(
                "stats-load-older",
                tr(
                    &self.translator,
                    if self.older_failed {
                        "loadOlder.failed"
                    } else {
                        "loadOlder"
                    },
                    &no_params,
                ),
                true,
                UiAction::LoadOlder,
                cx,
            )
        };

        let mut table_body = div().w_full().flex().flex_col();
        if self.turns.is_empty() {
            table_body = table_body.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .py(px(48.0))
                    .text_color(palette.alias_label_secondary)
                    .child(SharedString::from(tr(
                        &self.translator,
                        "empty",
                        &no_params,
                    ))),
            );
        } else {
            let visibility_scroll = self.scroll.clone();
            let visibility_entity = cx.weak_entity();
            table_body = table_body
                .on_children_prepainted(move |child_bounds, _window, app| {
                    let viewport = visibility_scroll.bounds();
                    let mut visible = BTreeSet::new();
                    for (position, turn) in &turn_row_positions {
                        if child_bounds
                            .get(position + 2)
                            .is_some_and(|row| row.intersects(&viewport))
                        {
                            visible.insert(*turn);
                        }
                    }
                    let _ = visibility_entity.update(app, |this, cx| {
                        if this.visible_turns != visible {
                            this.visible_turns = visible;
                            cx.notify();
                        }
                    });
                })
                .child(
                    div()
                        .w_full()
                        .flex()
                        .justify_center()
                        .py(px(4.0))
                        .child(older),
                )
                .child(header)
                .children(rendered);
        }

        let scroll = div()
            .id("stats-rows-scroll")
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_scroll_wheel(cx.listener(|view, _event, _window, cx| {
                if -view.scroll.offset().y <= px(LOAD_OLDER_THRESHOLD as f32) {
                    view.request_older(cx);
                }
            }))
            .px(px(20.0))
            .pb(px(16.0))
            .child(table_body);

        let show_totals = self.state.show_totals;
        let show_events = self.state.show_events;
        let show_context_delta = self.state.show_context_delta;
        let context_mode = self.state.context_mode;
        let summary = tr(
            &self.translator,
            "summary",
            &translate_params([
                ("turns", self.turns.len().to_string()),
                ("steps", self.step_count.to_string()),
            ]),
        );
        let expand_caption = tr(
            &self.translator,
            if self.all_turns_open() {
                "collapse.all"
            } else {
                "expand.all"
            },
            &no_params,
        );
        let controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(palette.alias_label_secondary)
                    .child(SharedString::from(tr(
                        &self.translator,
                        "table.showTotals",
                        &no_params,
                    ))),
            )
            .child(stats_switch(
                "stats-show-totals",
                show_totals,
                UiAction::SetShowTotals(!show_totals),
                cx,
            ))
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(palette.alias_label_secondary)
                    .child(SharedString::from(tr(
                        &self.translator,
                        "event.show",
                        &no_params,
                    ))),
            )
            .child(stats_switch(
                "stats-show-events",
                show_events,
                UiAction::SetShowEvents(!show_events),
                cx,
            ))
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(palette.alias_label_secondary)
                    .child(SharedString::from(tr(
                        &self.translator,
                        "context.delta.show",
                        &no_params,
                    ))),
            )
            .child(stats_switch(
                "stats-show-context-delta",
                show_context_delta,
                UiAction::SetShowContextDelta(!show_context_delta),
                cx,
            ))
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(palette.alias_label_secondary)
                    .child(SharedString::from(tr(
                        &self.translator,
                        "contextMode.label",
                        &no_params,
                    ))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(segmented_button(
                        "stats-context-latest",
                        tr(&self.translator, "contextMode.latest", &no_params),
                        context_mode == ContextMode::Latest,
                        UiAction::SetContextMode(ContextMode::Latest),
                        cx,
                    ))
                    .child(segmented_button(
                        "stats-context-cumulative",
                        tr(&self.translator, "contextMode.cumulative", &no_params),
                        context_mode == ContextMode::Cumulative,
                        UiAction::SetContextMode(ContextMode::Cumulative),
                        cx,
                    )),
            );

        let toolbar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.0))
            .px(px(20.0))
            .py(px(8.0))
            .border_t(px(0.5))
            .border_color(palette.alias_border_l1)
            .bg(palette.alias_bg_layer_1)
            .child(
                div()
                    .flex_1()
                    .text_size(px(11.0))
                    .text_color(palette.alias_label_secondary)
                    .child(SharedString::from(summary)),
            )
            .child(controls)
            .child(table_button_control(
                "stats-toggle-all",
                expand_caption,
                !self.turns.is_empty(),
                UiAction::ToggleAllTurns,
                cx,
            ));

        let mut root = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(palette.alias_bg_base)
            .text_color(palette.alias_label_primary)
            .child(scroll)
            .child(toolbar);
        if let Some(lightbox) = &self.lightbox {
            root = root.child(
                div()
                    .absolute()
                    .inset(px(0.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .id("stats-lightbox")
                    .focusable()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|view, _event, _window, cx| {
                            view.apply_action(&UiAction::CloseLightbox, cx);
                        }),
                    )
                    .on_key_down(cx.listener(|view, event: &KeyDownEvent, _window, cx| {
                        if event.keystroke.key == "escape" {
                            cx.stop_propagation();
                            view.apply_action(&UiAction::CloseLightbox, cx);
                        }
                    }))
                    .bg(dsh_ui_prelude::gpui::Rgba {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        a: 0.72,
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .max_w(relative(0.9))
                            .max_h(relative(0.9))
                            .child(
                                img(SharedString::from(lightbox.src.clone()))
                                    .max_w_full()
                                    .max_h_full(),
                            )
                            .child(SharedString::from(lightbox.alt.clone())),
                    ),
            );
        }
        root
    }
}
