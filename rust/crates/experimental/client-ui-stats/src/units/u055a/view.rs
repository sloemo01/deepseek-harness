//! Native GPUI adapter for the semantic statistics rows.
//!
//! No browser, React runtime, or webview is involved: the semantic rows are
//! lowered directly to GPUI elements and interactions mutate [`ViewState`] in
//! this entity. Logical classes are mapped to the same design tokens and fixed
//! column shares declared by `stats.module.css`.

use super::logic::{COPY_FEEDBACK_MS, CopyStatus, StatsTranslate, default_turn_open, total_span};
use super::model::{
    EMPTY_STEP_VIEW, ImageAttachmentRef, LightboxImage, LoadOlderResult, StatsSnapshot,
    StatsTurnMetrics, StepViewState, TimeState, ViewState,
};
use super::rows::turn_rows;
use super::tree::{UiAction, UiElement, UiNode, UiTag};
use dsh_ui_prelude::gpui::{
    AnyElement, App, ClipboardItem, Context, Div, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
    StyledImage, Timer, Window, div, img, px, relative,
};
use dsh_ui_prelude::theme::ActiveTheme;
use std::collections::BTreeMap;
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
/// Snapshot source shape shared with the client store. It is declared here so
/// the injected face has the exact subscribe/getSnapshot separation without a
/// dependency on the still independently owned store migration unit.
pub trait ObservableSnapshot<T>: Send + Sync {
    fn get_snapshot(&self) -> T;
    fn subscribe(&self, listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn Fn() + Send + Sync>;
}

/// Snapshot sources bound by the business-face injector.
pub struct StatsViewHooks {
    pub stats: Arc<dyn ObservableSnapshot<StatsSnapshot>>,
}

/// Business face injected by the host plugin.
pub struct StatsViewInjected {
    pub hooks: StatsViewHooks,
    pub load_older:
        Arc<dyn Fn() -> Pin<Box<dyn Future<Output = LoadOlderResult> + Send>> + Send + Sync>,
    pub cancel: Arc<dyn Fn() + Send + Sync>,
    pub load_image: LoadImage,
}

/// Stateful native rows surface. The surrounding conversation view owns snapshot
/// assembly; this entity owns exactly the interactive state `StatsTable.tsx`
/// owns in React.
pub struct StatsRowsView {
    pub turns: Vec<StatsTurnMetrics>,
    pub state: ViewState,
    pub translator: StatsTranslate,
    pub now: f64,
    pub image_loader: Option<LoadImage>,
    pub image_states: BTreeMap<String, super::model::ImageLoad>,
    pub lightbox: Option<LightboxImage>,
    pub copy_states: BTreeMap<String, (CopyStatus, u64)>,
}

impl StatsRowsView {
    pub fn new(translator: StatsTranslate) -> Self {
        Self {
            turns: Vec::new(),
            state: ViewState::default(),
            translator,
            now: 0.0,
            image_loader: None,
            image_states: BTreeMap::new(),
            lightbox: None,
            copy_states: BTreeMap::new(),
        }
    }

    /// Replace the projected conversation statistics.
    pub fn update_snapshot(&mut self, snapshot: &StatsSnapshot, now: f64) {
        self.turns = snapshot.turns.clone();
        self.now = now;
    }

    /// Install the host image cache resolver.
    pub fn set_image_loader(&mut self, loader: Option<LoadImage>) {
        self.image_loader = loader;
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

    fn step_state(&self, turn: u64) -> &StepViewState {
        self.state.step_views.get(&turn).unwrap_or(&EMPTY_STEP_VIEW)
    }

    fn find_attachment(&self, attachment_id: &str) -> Option<ImageAttachmentRef> {
        self.turns
            .iter()
            .flat_map(|turn| turn.prompt_images.iter())
            .find(|attachment| attachment.attachment_id == attachment_id)
            .cloned()
    }

    /// Apply one semantic row action. This is the native equivalent of the
    /// oracle's click handlers; buttons that call `stopPropagation` in the
    /// oracle carry that fact in the semantic tree and are only attached to
    /// their own element here.
    pub fn apply_action(&mut self, action: &UiAction, cx: &mut Context<Self>) {
        match action {
            UiAction::ToggleTurn { turn } => {
                let open = self.turn_open(*turn);
                self.state.open_turns.insert(*turn, !open);
            }
            UiAction::ToggleStepDetail { turn, step } => {
                let state = self.state.step_views.entry(*turn).or_default();
                let open = state.open.get(step).copied().unwrap_or(false);
                state.open.insert(*step, !open);
            }
            UiAction::StepControl { turn, patch } => {
                let state = self.state.step_views.entry(*turn).or_default();
                *state = state.patched(patch);
            }
            UiAction::ToggleRaw {
                turn,
                step: _,
                call_id,
            } => {
                let state = self.state.step_views.entry(*turn).or_default();
                let raw = state.raw.get(call_id).copied().unwrap_or(false);
                state.raw.insert(call_id.clone(), !raw);
            }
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
                self.image_states
                    .insert(attachment_id.clone(), super::model::ImageLoad::Loading);
            }
            UiAction::CloseLightbox => self.lightbox = None,
            UiAction::Activate => {}
        }
        cx.notify();
    }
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
        interactive.into_any_element()
    }
}

impl Render for StatsRowsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        let latest = self.latest_turn();
        let turn_scale = self.turns.iter().fold(0.0, |max, turn| {
            total_span(&TimeState::from(turn), self.now)
                .filter(|span| *span > max)
                .unwrap_or(max)
        });
        let mut rows = Vec::new();
        for turn in &self.turns {
            let open = self
                .state
                .open_turns
                .get(&turn.turn)
                .copied()
                .unwrap_or_else(|| default_turn_open(self.state.mode, turn.turn, latest));
            let state = self.step_state(turn.turn).clone();
            rows.extend(turn_rows(&super::rows::TurnRowsOptions {
                turn,
                t: &self.translator,
                now: self.now,
                open,
                state: &state,
                turn_scale,
                context_mode: self.state.context_mode,
                show_events: self.state.show_events,
                show_context_delta: self.state.show_context_delta,
                context_delta: None,
            }));
        }
        let mut counter = 0usize;
        let rendered = rows
            .iter()
            .map(|row| self.render_node(row, cx, &mut counter, None, None))
            .collect::<Vec<_>>();
        let mut root = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(palette.alias_bg_base)
            .text_color(palette.alias_label_primary)
            .child(
                div()
                    .id("stats-rows-scroll")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .px(px(20.0))
                    .pb(px(16.0))
                    .child(div().w_full().flex().flex_col().children(rendered)),
            );
        if let Some(lightbox) = &self.lightbox {
            root = root.child(
                div()
                    .absolute()
                    .inset(px(0.0))
                    .flex()
                    .items_center()
                    .justify_center()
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
