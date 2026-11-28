//! Native GPUI renderings of `AgentPresetLabel`, `CreatePluginMenuItem`,
//! `AgentPresetSeat`, `AgentPresetSection` and `PresetGuideDialog`.
//!
//! Views take snapshots and callbacks only (the slot `inject` face); the
//! controllers owning roster reads and Host writes live outside this unit.

use std::rc::Rc;
use std::time::Duration;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, Animation, AnimationExt, AnyElement, App, Context, Entity, FocusHandle, Focusable,
    KeyDownEvent, ScrollHandle, SharedString, Window, div, px, relative,
};
use dsh_ui_prelude::metrics::{motion, radius};
use dsh_ui_prelude::{ActiveTheme, Elevation, FocusRing, icon};

use super::copy::AgentPresetCopy;
use super::model::{self, *};
use super::style;

/// Callback with no argument (`load`, `closeView`, `introduced`, `startCreatorDraft`).
pub type Action = Rc<dyn Fn(&mut Window, &mut App)>;
/// Callback over a preset id (`select`, `view`, `makeDefault`).
pub type IdAction = Rc<dyn Fn(&str, &mut Window, &mut App)>;

#[derive(Clone)]
struct TextTooltip(SharedString);

impl Render for TextTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .max_w(px(360.0))
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(radius::SM))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .text_size(px(12.0))
            .line_height(px(18.0))
            .child(self.0.clone())
    }
}

fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| TextTooltip(text.clone())).into()
}

/// Session-header label; `row_width` is the enclosing title row (container query).
pub fn header_label(
    preset: Option<&str>,
    roster: &AgentPresetSettingsState,
    row_width: f32,
    copy: &AgentPresetCopy,
    cx: &App,
) -> Option<AnyElement> {
    let (text, title) = model::header_label(preset, &roster.options, copy)?;
    if row_width <= style::label::HIDE_BELOW_ROW {
        return None;
    }
    let p = cx.theme().palette;
    Some(
        div()
            .id("agent-preset-label")
            .flex()
            .items_center()
            .gap(px(style::label::GAP))
            .max_w(px(style::label::MAX_WIDTH))
            .h(px(style::label::HEIGHT))
            .pr(px(2.0))
            .rounded(px(radius::XS))
            .bg(p.alias_interactive_bg_hover)
            .text_size(px(style::label::FONT))
            .line_height(px(style::label::HEIGHT))
            .text_color(p.alias_label_tertiary)
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .tooltip(tooltip(title))
            .child(
                icon("agent-preset-outline")
                    .size(style::label::ICON)
                    .color(p.alias_label_tertiary),
            )
            .child(text)
            .into_any_element(),
    )
}

/// `plugins.add.actions` item: closes the menu (`on_dismiss`) before entering Creator.
pub fn create_plugin_menu_item(
    roster: &AgentPresetSettingsState,
    copy: &AgentPresetCopy,
    on_dismiss: Action,
    start_creator_draft: Action,
    cx: &App,
) -> AnyElement {
    let (enabled, description) = create_plugin_item(roster, copy);
    let p = cx.theme().palette;
    let item = div()
        .id("create-plugin")
        .flex()
        .items_start()
        .gap(px(8.0))
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(radius::SM))
        .text_size(px(14.0))
        .line_height(px(22.0))
        .text_color(if enabled {
            p.alias_label_primary
        } else {
            p.alias_label_tertiary
        })
        .child(
            icon("agent-preset-outline")
                .size(14.0)
                .color(p.alias_menu_icon),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .min_w_0()
                .child(copy.t("createPlugin"))
                .child(
                    div()
                        .id("create-plugin-description")
                        .max_h(px(36.0))
                        .line_clamp(2)
                        .overflow_hidden()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(p.alias_label_secondary)
                        .tooltip(tooltip(description.clone()))
                        .child(description),
                ),
        );
    if !enabled {
        return item.cursor_default().into_any_element();
    }
    item.cursor_pointer()
        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
        .on_click(move |_, window, cx| {
            on_dismiss(window, cx);
            start_creator_draft(window, cx);
        })
        .into_any_element()
}

/// Inject face of the hero chip (`AgentPresetSeatInjected`).
#[derive(Clone)]
pub struct SeatActions {
    pub load: Action,
    /// Stage one preset; resolves to the refusal reason, surfaced through [`AgentPresetSeatState::error`].
    pub select: IdAction,
    pub dismiss_refusal: Rc<dyn Fn(&SeatError, &mut Window, &mut App)>,
    pub introduced: Action,
}

/// New-session chip with its menu, introduce cue and refusal Toast.
pub struct AgentPresetSeatView {
    state: AgentPresetSeatState,
    developer_tools: bool,
    /// Whether this seat's session is retained by the main view (or unbound).
    main: bool,
    copy: AgentPresetCopy,
    actions: SeatActions,
    open: bool,
    introducing: Option<u64>,
    toast: Option<(u64, SeatError)>,
    seq: u64,
    reduced_motion: bool,
    focus: FocusHandle,
}

impl AgentPresetSeatView {
    pub fn new(
        copy: AgentPresetCopy,
        actions: SeatActions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        (actions.load)(window, cx);
        Self {
            state: AgentPresetSeatState::default(),
            developer_tools: true,
            main: true,
            copy,
            actions,
            open: false,
            introducing: None,
            toast: None,
            seq: 0,
            reduced_motion: false,
            focus: cx.focus_handle(),
        }
    }

    /// `prefers-reduced-motion: reduce` skips the introduce run.
    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.reduced_motion = reduced;
    }

    pub fn set_main(&mut self, main: bool, cx: &mut Context<Self>) {
        self.main = main;
        cx.notify();
    }

    /// Publish a new seat snapshot and Coding Tools value, replaying the renderer effects.
    pub fn update(
        &mut self,
        state: AgentPresetSeatState,
        developer_tools: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options_before = seat_options(&self.state, self.developer_tools).len();
        if state.error != self.state.error {
            self.toast = match &state.error {
                Some(error @ SeatError::Refused { .. }) => {
                    self.seq += 1;
                    Some((self.seq, error.clone()))
                }
                _ => None,
            };
            if let Some((seq, error)) = self.toast.clone() {
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(intro::REFUSAL_HOLD).await;
                    this.update_in(cx, |this, window, cx| {
                        if this.toast.as_ref().is_some_and(|(s, _)| *s == seq) {
                            this.toast = None;
                            (this.actions.dismiss_refusal)(&error, window, cx);
                            cx.notify();
                        }
                    })
                    .ok();
                })
                .detach();
            }
        }
        let options_after = seat_options(&state, developer_tools).len();
        if developer_tools != self.developer_tools || options_after != options_before {
            self.open = false;
        }
        self.state = state;
        self.developer_tools = developer_tools;
        self.arm_intro(window, cx);
        cx.notify();
    }

    fn arm_intro(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.state.introduce || !seat_ready(&self.state) || self.introducing.is_some() {
            return;
        }
        let count = seat_label(&self.state, &self.copy).chars().count();
        if count == 0 || self.reduced_motion {
            (self.actions.introduced)(window, cx);
            return;
        }
        self.seq += 1;
        let run = self.seq;
        self.introducing = Some(run);
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(intro::total(count)).await;
            this.update_in(cx, |this, window, cx| {
                if this.introducing == Some(run) {
                    this.introducing = None;
                    (this.actions.introduced)(window, cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn label_element(&self, label: String) -> AnyElement {
        let Some(run) = self.introducing else {
            return div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label)
                .into_any_element();
        };
        let chars: Vec<char> = label.chars().collect();
        let count = chars.len();
        div()
            .flex()
            .min_w_0()
            .overflow_hidden()
            .children(
                chars
                    .into_iter()
                    .enumerate()
                    .map(move |(index, character)| {
                        let delay = intro::char_delay_ms(index, count);
                        let total = delay + intro::CHAR_FADE_MS as f32;
                        div()
                            .relative()
                            .whitespace_nowrap()
                            .child(character.to_string())
                            .with_animation(
                                ("seat-char", run as usize * 4096 + index),
                                Animation::new(Duration::from_secs_f32(total / 1000.0)),
                                move |el, t| {
                                    let local = ((t * total - delay) / intro::CHAR_FADE_MS as f32)
                                        .clamp(0.0, 1.0);
                                    // `ease-out`.
                                    let eased = motion::cubic_bezier((0.0, 0.0, 0.58, 1.0), local);
                                    el.opacity(eased)
                                        .top(px(intro::CHAR_RISE_PX * (1.0 - eased)))
                                },
                            )
                    }),
            )
            .into_any_element()
    }
}

impl Focusable for AgentPresetSeatView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for AgentPresetSeatView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let mut root = div().relative().flex().flex_col();
        if let Some((_, SeatError::Refused { preset, reason })) = &self.toast {
            let name = preset_display_text(
                &preset.id,
                preset.name.as_deref(),
                preset.description.as_deref(),
                &self.copy,
            )
            .name;
            root = root.child(
                div()
                    .absolute()
                    .bottom(relative(1.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .py(px(10.0))
                    .rounded(px(radius::MD))
                    .bg(p.alias_toast_bg)
                    .text_color(p.alias_toast_label)
                    .text_size(px(14.0))
                    .child(
                        icon("warning-outline")
                            .size(16.0)
                            .color(p.alias_toast_label),
                    )
                    .child(
                        self.copy
                            .t_with("switchRefused", &[("name", &name), ("reason", reason)]),
                    ),
            );
        }
        if !self.main || !seat_ready(&self.state) {
            return root;
        }
        let options = seat_options(&self.state, self.developer_tools);
        let expanded = self.open && !options.is_empty();
        let disabled = self.state.busy || options.is_empty();
        let label = seat_label(&self.state, &self.copy);
        let mut glyph = div().flex_none().child(
            icon("agent-preset-outline")
                .size(style::seat::ICON)
                .color(p.alias_label_primary),
        );
        if let Some(run) = self.introducing {
            let glyph_box = glyph;
            glyph = div().child(
                glyph_box.with_animation(
                    ("seat-icon", run as usize),
                    Animation::new(Duration::from_millis(intro::TEXT_DELAY_MS))
                        .with_easing(|t| motion::cubic_bezier(intro::ICON_EASE, t)),
                    |el, t| el.opacity(t),
                ),
            );
        }
        let chip = div()
            .id("agent-preset-seat")
            .track_focus(&self.focus)
            .focus_ring(cx)
            .flex()
            .items_center()
            .gap(px(style::seat::GAP))
            .min_w(px(style::seat::ANCHOR_MIN))
            .max_w(px(style::seat::MAX_WIDTH))
            .min_h(px(style::seat::MIN_HEIGHT))
            .px(px(style::seat::PAD_X))
            .rounded(px(radius::SM))
            .text_size(px(style::seat::FONT))
            .line_height(px(style::seat::LINE))
            .font_weight(gpui::FontWeight::MEDIUM)
            .whitespace_nowrap()
            .text_color(if disabled {
                p.alias_label_dimmed
            } else {
                p.alias_label_primary
            })
            .when(expanded, |el| el.bg(p.alias_interactive_bg_hover))
            .tooltip(tooltip(seat_title(&self.state, &self.copy)))
            .child(glyph)
            .child(self.label_element(label))
            .child(
                icon("chevron-down-outline")
                    .size(style::seat::CHEVRON)
                    .color(p.alias_label_caption),
            );
        let chip = if disabled {
            chip.cursor_default()
        } else {
            chip.cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open = !this.open;
                    cx.notify();
                }))
        };
        root = root.child(chip);
        if expanded {
            let current = self.state.current.clone();
            let menu =
                div()
                    .id("agent-preset-menu")
                    .absolute()
                    .top(relative(1.0))
                    .left_0()
                    .mt(px(4.0))
                    .p(px(4.0))
                    .flex()
                    .flex_col()
                    .rounded(px(radius::MD))
                    .bg(p.alias_bg_layer_3)
                    .shadow(cx.theme().elevation_panel(p.alias_border_l2))
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.open = false;
                        cx.notify();
                    }))
                    .children(options.into_iter().map(|option| {
                        let text = preset_display_text(
                            &option.id,
                            option.name.as_deref(),
                            option.description.as_deref(),
                            &self.copy,
                        );
                        let selected = option.id == current;
                        let id = option.id.clone();
                        div()
                            .id(SharedString::from(format!("preset-{}", option.id)))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .max_w(px(style::seat::ITEM_MAX))
                            .px(px(8.0))
                            .py(px(6.0))
                            .rounded(px(radius::SM))
                            .cursor_pointer()
                            .when(selected, |el| el.bg(p.alias_interactive_bg_active))
                            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .line_height(px(20.0))
                                    .text_color(p.alias_label_primary)
                                    .child(text.name),
                            )
                            .child(
                                div()
                                    .text_size(px(style::seat::ITEM_DESC_FONT))
                                    .line_height(px(style::seat::ITEM_DESC_LINE))
                                    .text_color(p.alias_label_caption)
                                    .whitespace_normal()
                                    .child(text.description.unwrap_or_else(|| {
                                        self.copy.t("noDescription").to_string()
                                    })),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open = false;
                                (this.actions.select)(&id, window, cx);
                                cx.notify();
                            }))
                    }));
            root = root.child(gpui::deferred(menu));
        }
        root.on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
            if this.open && event.keystroke.key == "escape" {
                this.open = false;
                cx.notify();
            }
        }))
    }
}

/// Inject face of the settings section (`AgentPresetSectionInjected`).
#[derive(Clone)]
pub struct SectionActions {
    pub load: Action,
    pub view: IdAction,
    pub close_view: Action,
    pub make_default: IdAction,
    /// Absent without a conversation flow.
    pub start_creator_draft: Option<Action>,
    /// The settings shell's `close`.
    pub close_settings: Action,
}

/// Settings › Agent presets.
pub struct AgentPresetSectionView {
    state: AgentPresetSectionState,
    developer_tools: bool,
    /// `(pointer: coarse)` removes the four-line clamp.
    coarse_pointer: bool,
    copy: AgentPresetCopy,
    actions: SectionActions,
    width: f32,
    guide: Option<(PresetGuide, Entity<PresetGuideDialog>)>,
    view_trigger: Option<FocusHandle>,
    card_focus: Vec<(String, FocusHandle, FocusHandle)>,
    viewer_focus: FocusHandle,
    viewer_scroll: ScrollHandle,
    keepalive: Vec<Box<dyn std::any::Any>>,
}

impl AgentPresetSectionView {
    pub fn new(
        copy: AgentPresetCopy,
        actions: SectionActions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        (actions.load)(window, cx);
        Self {
            state: AgentPresetSectionState::default(),
            developer_tools: true,
            coarse_pointer: false,
            copy,
            actions,
            width: style::section::MAX_WIDTH,
            guide: None,
            view_trigger: None,
            card_focus: Vec::new(),
            viewer_focus: cx.focus_handle(),
            viewer_scroll: ScrollHandle::new(),
            keepalive: Vec::new(),
        }
    }

    pub fn update(
        &mut self,
        state: AgentPresetSectionState,
        developer_tools: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opened = self.state.view.is_none() && state.view.is_some();
        // Focus handles belong to live roster cards. Custom presets may be
        // renamed or removed across reloads; retaining their handles would
        // grow this view without bound even though the live roster is bounded.
        self.card_focus
            .retain(|(id, _, _)| state.rows.iter().any(|row| &row.id == id));
        self.state = state;
        self.developer_tools = developer_tools;
        if opened {
            window.focus(&self.viewer_focus);
        }
        cx.notify();
    }

    /// Retain integration subscriptions/tasks for this view's lifetime.
    pub fn hold(&mut self, value: Box<dyn std::any::Any>) {
        self.keepalive.push(value);
    }

    pub fn set_width(&mut self, width: f32, coarse_pointer: bool, cx: &mut Context<Self>) {
        self.width = width.min(style::section::MAX_WIDTH);
        self.coarse_pointer = coarse_pointer;
        cx.notify();
    }

    /// Leaving Settings clears the viewer (the unmount effect).
    pub fn unmount(&mut self, window: &mut Window, cx: &mut App) {
        (self.actions.close_view)(window, cx);
    }

    fn close_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.actions.close_view)(window, cx);
        if let Some(trigger) = &self.view_trigger {
            window.focus(trigger);
        }
        cx.notify();
    }

    fn handles(&mut self, id: &str, cx: &mut Context<Self>) -> (FocusHandle, FocusHandle) {
        if let Some((_, a, b)) = self.card_focus.iter().find(|(i, _, _)| i == id) {
            return (a.clone(), b.clone());
        }
        let pair = (cx.focus_handle(), cx.focus_handle());
        self.card_focus
            .push((id.to_string(), pair.0.clone(), pair.1.clone()));
        pair
    }

    fn card(&mut self, row: &AgentPresetRow, built_in: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette;
        let code_family = cx.theme().typography.code_family.clone();
        let copy = self.copy;
        let display = preset_display_text(
            &row.id,
            row.name.as_deref(),
            row.description.as_deref(),
            &copy,
        );
        let action = selection_action(row, &copy);
        let disabled = card_disabled(row, self.state.saving);
        let (body_focus, view_focus) = self.handles(&row.id, cx);
        let description = display
            .description
            .clone()
            .unwrap_or_else(|| copy.t("noDescription").to_string());
        let group_tag = copy.t(if row.is_default {
            "inUse"
        } else if built_in {
            "builtInGroup"
        } else {
            "customGroup"
        });
        let tag = div()
            .flex_none()
            .px(px(6.0))
            .rounded(px(radius::XS))
            .text_size(px(11.0))
            .line_height(px(18.0))
            .map(|el| {
                if row.is_default {
                    el.bg(p.alias_label_primary).text_color(p.alias_bg_layer_3)
                } else {
                    el.border(px(0.5))
                        .border_color(p.alias_border_l3)
                        .text_color(p.alias_label_tertiary)
                }
            })
            .child(group_tag);
        let broken_badge = row.broken.clone().map(|reason| {
            div()
                .id(SharedString::from(format!("broken-{}", row.id)))
                .flex_none()
                .px(px(8.0))
                .py(px(1.0))
                .rounded(px(radius::PILL))
                .text_size(px(11.0))
                .line_height(px(17.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .bg(p.alias_state_error_primary)
                .text_color(p.alias_bg_layer_3)
                .tooltip(tooltip(reason))
                .child(copy.t("brokenBadge"))
        });
        let desc = div()
            .id(SharedString::from(format!("desc-{}", row.id)))
            .text_size(px(style::section::DESC_FONT))
            .line_height(px(style::section::DESC_LINE))
            .text_color(p.alias_label_secondary)
            .when(!self.coarse_pointer, |el| {
                el.line_clamp(style::section::DESC_LINES)
                    .max_h(px(
                        style::section::DESC_LINE * style::section::DESC_LINES as f32
                    ))
                    .overflow_hidden()
                    .tooltip(tooltip(description.clone()))
            })
            .child(description);
        let id = row.id.clone();
        let broken = row.broken.is_some();
        let body = div()
            .id(SharedString::from(format!("card-{}", row.id)))
            .track_focus(&body_focus)
            .focus_ring_inset(cx)
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .pt(px(style::section::CARD_PAD.0))
            .px(px(style::section::CARD_PAD.1))
            .pb(px(style::section::CARD_PAD.2))
            .rounded_t(px(radius::XL))
            .tooltip(tooltip(action))
            .when(disabled || broken, |el| el.cursor_default())
            .when(!disabled && !broken, |el| el.cursor_pointer())
            .when(!disabled, |el| {
                let make_default = self.actions.make_default.clone();
                el.on_click(move |_, window, cx| {
                    if !broken {
                        make_default(&id, window, cx);
                    }
                })
            })
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(px(style::section::NAME_FONT))
                                    .line_height(px(style::section::NAME_LINE))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(display.name.clone()),
                            )
                            .children(broken_badge)
                            .child(tag),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(relative(0.35))
                            .font_family(code_family.clone())
                            .text_size(px(style::section::ID_FONT))
                            .line_height(px(style::section::ID_LINE))
                            .text_color(p.alias_label_tertiary)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(row.id.clone()),
                    ),
            )
            .child(desc)
            .when(self.coarse_pointer, |el| {
                el.children(row.broken.clone().map(|reason| {
                    div()
                        .text_size(px(12.0))
                        .text_color(p.alias_state_error_primary)
                        .child(reason)
                }))
            });
        let help = preset_guide(&row.id, if built_in { "system" } else { "user" });
        let help_button = |label: SharedString,
                           page: PresetGuidePage,
                           guide: PresetGuide,
                           id: String,
                           cx: &mut Context<Self>| {
            div()
                .id(SharedString::from(format!("{id}-{page:?}")))
                .px(px(6.0))
                .py(px(5.0))
                .min_h(px(28.0))
                .rounded(px(radius::SM))
                .text_size(px(12.0))
                .text_color(p.alias_label_tertiary)
                .cursor_pointer()
                .hover(move |s| {
                    s.text_color(p.alias_label_primary)
                        .bg(p.alias_interactive_bg_hover)
                })
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let copy = this.copy;
                    let dialog = cx.new(|cx| PresetGuideDialog::new(guide, page, copy, window, cx));
                    cx.subscribe(&dialog, |this, _, _: &GuideClosed, cx| {
                        this.guide = None;
                        cx.notify();
                    })
                    .detach();
                    this.guide = Some((guide, dialog));
                    cx.notify();
                }))
        };
        let foot_help = help.map(|guide| {
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .mr_auto()
                .child(help_button(
                    copy.t("modeExplanation"),
                    PresetGuidePage::Explanation,
                    guide,
                    row.id.clone(),
                    cx,
                ))
                .child(help_button(
                    copy.t("howToUse"),
                    PresetGuidePage::Usage,
                    guide,
                    row.id.clone(),
                    cx,
                ))
        });
        let view_id = row.id.clone();
        let view_button = div()
            .id(SharedString::from(format!("view-{}", row.id)))
            .track_focus(&view_focus)
            .focus_ring_inset(cx)
            .p(px(6.0))
            .rounded(px(radius::SM))
            .text_color(p.alias_label_tertiary)
            .cursor_pointer()
            .hover(move |s| s.bg(p.alias_bg_layer_1).text_color(p.alias_label_primary))
            .tooltip(tooltip(copy.t("view")))
            .child(icon("browse-outline").size(16.0))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.view_trigger = Some(view_focus.clone());
                (this.actions.view)(&view_id, window, cx);
            }));
        let border = if row.broken.is_some() {
            p.alias_state_error_primary
        } else if row.is_default {
            p.alias_border_selected
        } else {
            style::settings_card_stroke(&p)
        };
        div()
            .id(SharedString::from(format!("preset-card-{}", row.id)))
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(style::section::CARD_MIN))
            .border(px(0.5))
            .border_color(border)
            .rounded(px(radius::XL))
            .bg(if row.is_default {
                p.alias_bg_module_platform
            } else {
                style::settings_card_fill(&p)
            })
            .when(!row.is_default, |el| {
                el.hover(move |s| s.bg(p.alias_interactive_bg_hover))
            })
            .child(body)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(px(2.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .border_t(px(0.5))
                    .border_color(p.alias_border_l2)
                    .children(foot_help)
                    .child(view_button),
            )
            .into_any_element()
    }

    fn viewer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let view = self.state.view.as_ref()?;
        let p = cx.theme().palette;
        let code_family = cx.theme().typography.code_family.clone();
        let title = viewer_title(&self.state, &self.copy);
        let close = self.copy.t("close");
        let panel = div()
            .id("preset-viewer")
            .track_focus(&self.viewer_focus)
            .w(px(style::section::VIEWER_WIDTH))
            .max_w_full()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .p(px(24.0))
            .rounded(px(radius::PANEL))
            .bg(p.alias_bg_layer_3)
            .shadow(cx.theme().elevation_prominent(p.alias_border_l2))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.close_viewer(window, cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(16.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(title)
                    .child(
                        div()
                            .id("viewer-close-x")
                            .cursor_pointer()
                            .rounded(px(radius::SM))
                            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                            .tooltip(tooltip(close.clone()))
                            .child(icon("close-outline").size(18.0))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.close_viewer(window, cx)),
                            ),
                    ),
            )
            .child(
                dsh_ui_prelude::components::scroll_area(
                    "viewer-code",
                    &self.viewer_scroll,
                    Elevation::L2,
                    div()
                        .p(px(12.0))
                        .font_family(code_family)
                        .text_size(px(style::section::VIEWER_FONT))
                        .line_height(px(style::section::VIEWER_FONT * 1.5))
                        .text_color(p.alias_label_secondary)
                        .whitespace_nowrap()
                        .children(
                            view.content
                                .replace('\t', "  ")
                                .lines()
                                .map(|l| div().child(l.to_string()))
                                .collect::<Vec<_>>(),
                        ),
                    cx,
                )
                .max_h(px(style::section::VIEWER_MAX_HEIGHT))
                .border(px(0.5))
                .border_color(p.alias_border_l4)
                .rounded(px(radius::LG))
                .bg(p.alias_bg_layer_2),
            )
            .child(
                div().flex().justify_end().child(
                    div()
                        .id("viewer-close")
                        .px(px(16.0))
                        .py(px(6.0))
                        .rounded(px(radius::MD))
                        .border(px(1.0))
                        .border_color(p.alias_border_l3)
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                        .child(close)
                        .on_click(cx.listener(|this, _, window, cx| this.close_viewer(window, cx))),
                ),
            );
        Some(modal_overlay(panel.into_any_element(), cx))
    }
}

fn modal_overlay(panel: AnyElement, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    gpui::deferred(
        gpui::anchored().child(
            div()
                .occlude()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(p.alias_bg_mask_1)
                .child(panel),
        ),
    )
    .with_priority(2)
    .into_any_element()
}

impl Render for AgentPresetSectionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let has_flow = self.actions.start_creator_draft.is_some();
        let creator = creator_available(&self.state, has_flow);
        let groups = section_groups(&self.state, self.developer_tools, creator);
        let columns = style::section::columns(self.width);
        let mut sections = Vec::new();
        for (index, group) in groups.into_iter().enumerate() {
            let cards: Vec<AnyElement> = group
                .rows
                .iter()
                .map(|row| self.card(row, group.built_in, cx))
                .collect();
            let mut grid = div().flex().flex_col().gap(px(style::section::CARD_GAP));
            let mut cards = cards.into_iter().peekable();
            while cards.peek().is_some() {
                let mut line = div().flex().gap(px(style::section::CARD_GAP));
                for _ in 0..columns {
                    line = line.child(cards.next().unwrap_or_else(|| {
                        div()
                            .flex_1()
                            .min_w(px(style::section::CARD_MIN))
                            .into_any_element()
                    }));
                }
                grid = grid.child(line);
            }
            let entry = group.creator_entry.then(|| {
                let saving = self.state.saving;
                div()
                    .id("creator-draft")
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .h(px(style::section::CREATOR_HEIGHT))
                    .border(px(1.0))
                    .border_dashed()
                    .border_color(p.alias_border_l3)
                    .rounded(px(radius::LG))
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .text_color(p.alias_label_primary)
                    .when(saving, |el| el.opacity(0.4).cursor_default())
                    .when(!saving, |el| {
                        el.cursor_pointer()
                            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(start) = this.actions.start_creator_draft.clone() {
                                    start(window, cx);
                                    (this.actions.close_settings)(window, cx);
                                }
                            }))
                    })
                    .child(icon("plus-outline").size(14.0).color(p.alias_label_primary))
                    .child(self.copy.t("creatorDraft"))
            });
            sections.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(style::section::GROUP_GAP))
                    .when(index > 0, |el| el.mt(px(style::section::GROUP_EXTRA)))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(p.alias_label_tertiary)
                            .child(self.copy.t(if group.built_in {
                                "builtInGroup"
                            } else {
                                "customGroup"
                            })),
                    )
                    .when(!group.rows.is_empty(), |el| el.child(grid))
                    .children(entry),
            );
        }
        let _ = window;
        div()
            .flex()
            .flex_col()
            .gap(px(style::section::GAP))
            .max_w(px(style::section::MAX_WIDTH))
            .text_color(p.alias_label_primary)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(16.0))
                            .line_height(px(24.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(self.copy.t("nav")),
                    )
                    .child(
                        div()
                            .text_size(px(14.0))
                            .line_height(px(22.0))
                            .text_color(p.alias_label_tertiary)
                            .child(self.copy.t("sectionIntro")),
                    ),
            )
            .children(self.state.error.clone().map(|e| {
                div()
                    .text_size(px(12.0))
                    .text_color(p.alias_state_error_primary)
                    .child(e)
            }))
            .children(sections)
            .children(
                self.guide
                    .as_ref()
                    .map(|(_, dialog)| modal_overlay(dialog.clone().into_any_element(), cx)),
            )
            .children(self.viewer(cx))
    }
}

/// Emitted when the guide closes (Escape, ×); the section drops the dialog.
pub struct GuideClosed;

/// Read-only mode help with two tabs; each page keeps its own scroll position.
pub struct PresetGuideDialog {
    guide: PresetGuide,
    page: PresetGuidePage,
    copy: AgentPresetCopy,
    scroll: [ScrollHandle; 2],
    /// Close ×, explanation tab, usage tab, active panel: the Tab-trap order.
    focus: [FocusHandle; 4],
}

impl gpui::EventEmitter<GuideClosed> for PresetGuideDialog {}

impl PresetGuideDialog {
    pub fn new(
        guide: PresetGuide,
        page: PresetGuidePage,
        copy: AgentPresetCopy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = [
            cx.focus_handle(),
            cx.focus_handle(),
            cx.focus_handle(),
            cx.focus_handle(),
        ];
        // The selected tab takes focus on open.
        window.focus(
            &focus[if page == PresetGuidePage::Explanation {
                1
            } else {
                2
            }],
        );
        Self {
            guide,
            page,
            copy,
            scroll: [ScrollHandle::new(), ScrollHandle::new()],
            focus,
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                cx.emit(GuideClosed);
            }
            "tab" => {
                let focused = self.focus.iter().position(|f| f.is_focused(window));
                if let Some(next) =
                    trap_tab(focused, self.focus.len(), event.keystroke.modifiers.shift)
                {
                    cx.stop_propagation();
                    window.focus(&self.focus[next]);
                } else if let Some(i) = focused {
                    cx.stop_propagation();
                    let next = if event.keystroke.modifiers.shift {
                        i - 1
                    } else {
                        i + 1
                    };
                    window.focus(&self.focus[next]);
                }
            }
            "left" | "right"
                if self.focus[1].is_focused(window) || self.focus[2].is_focused(window) =>
            {
                self.page = if self.page == PresetGuidePage::Explanation {
                    PresetGuidePage::Usage
                } else {
                    PresetGuidePage::Explanation
                };
                window.focus(
                    &self.focus[if self.page == PresetGuidePage::Explanation {
                        1
                    } else {
                        2
                    }],
                );
                cx.notify();
            }
            _ => {}
        }
    }

    fn markdown(&self, text: &str, cx: &App) -> AnyElement {
        let p = cx.theme().palette;
        let mut column = div().flex().flex_col();
        for block in dsh_ui_prelude::markdown::parse(text) {
            let source = text.get(block.source.clone()).unwrap_or("").trim();
            let quote = source.starts_with('>');
            let heading = source.starts_with("### ");
            let body = source
                .trim_start_matches("### ")
                .lines()
                .map(|l| l.trim_start_matches('>').trim_start())
                .collect::<Vec<_>>()
                .join("\n");
            column = column.child(if heading {
                div()
                    .mt(px(28.0))
                    .mb(px(10.0))
                    .text_size(px(16.0))
                    .line_height(px(24.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(body)
            } else if quote {
                div()
                    .my(px(10.0))
                    .px(px(16.0))
                    .py(px(14.0))
                    .rounded(px(radius::LG))
                    .bg(p.alias_bg_module_platform)
                    .text_size(px(16.0))
                    .line_height(px(26.0))
                    .child(body)
            } else {
                div()
                    .mb(px(16.0))
                    .text_size(px(16.0))
                    .line_height(px(16.0 * 1.625))
                    .child(body)
            });
        }
        column.into_any_element()
    }
}

impl Focusable for PresetGuideDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus[3].clone()
    }
}

impl Render for PresetGuideDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let copy = self.copy;
        let tab = |label: SharedString,
                   page: PresetGuidePage,
                   focus: &FocusHandle,
                   current: PresetGuidePage,
                   cx: &mut Context<Self>| {
            let selected = page == current;
            div()
                .id(SharedString::from(format!("guide-tab-{page:?}")))
                .track_focus(focus)
                .focus_ring_inset(cx)
                .flex_1()
                .flex()
                .justify_center()
                .py(px(4.0))
                .rounded(px(radius::SM))
                .text_size(px(14.0))
                .cursor_pointer()
                .when(selected, |el| {
                    el.bg(p.alias_bg_layer_3).text_color(p.alias_label_primary)
                })
                .when(!selected, |el| el.text_color(p.alias_label_secondary))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.page = page;
                    cx.notify();
                }))
        };
        let index = if self.page == PresetGuidePage::Explanation {
            0
        } else {
            1
        };
        let panel_content =
            match self.page {
                PresetGuidePage::Explanation => self.markdown(&copy.t(self.guide.explanation), cx),
                PresetGuidePage::Usage => div()
                    .flex()
                    .flex_col()
                    .gap(px(style::guide::EXAMPLE_GAP))
                    .children(guide_examples(&copy.t(self.guide.usage)).into_iter().map(
                        |example| {
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(10.0))
                                        .mb(px(8.0))
                                        .child(
                                            div()
                                                .text_size(px(16.0))
                                                .line_height(px(24.0))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .child(example.title),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .px(px(6.0))
                                                .rounded(px(radius::XS))
                                                .bg(p.alias_interactive_bg_hover)
                                                .text_size(px(12.0))
                                                .text_color(p.alias_label_secondary)
                                                .child(icon("list-pen-outline").size(12.0))
                                                .child(copy.t("guideExampleTask")),
                                        ),
                                )
                                .child(self.markdown(&example.body, cx))
                        },
                    ))
                    .into_any_element(),
            };
        let (t, r, b, l) = style::guide::HEADER_PAD;
        div()
            .id("preset-guide")
            .w(px(style::guide::WIDTH))
            .h(px(style::guide::HEIGHT))
            .max_w_full()
            .max_h_full()
            .flex()
            .flex_col()
            .rounded(px(radius::PANEL))
            .bg(p.alias_bg_layer_3)
            .text_color(p.alias_label_primary)
            .shadow(cx.theme().elevation_prominent(p.alias_border_l2))
            .on_key_down(cx.listener(Self::key_down))
            .child(
                div()
                    .flex_none()
                    .pt(px(t))
                    .pr(px(r))
                    .pb(px(b))
                    .pl(px(l))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(16.0))
                            .child(
                                div()
                                    .text_size(px(style::guide::TITLE_FONT))
                                    .line_height(px(style::guide::TITLE_LINE))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(copy.t(self.guide.name)),
                            )
                            .child(
                                div()
                                    .id("guide-close")
                                    .track_focus(&self.focus[0])
                                    .focus_ring_inset(cx)
                                    .size(px(style::guide::CLOSE))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(radius::MD))
                                    .text_color(p.alias_label_tertiary)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                                    .tooltip(tooltip(copy.t("close")))
                                    .child(icon("close-outline").size(18.0))
                                    .on_click(cx.listener(|_, _, _, cx| cx.emit(GuideClosed))),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(8.0))
                            .text_size(px(14.0))
                            .line_height(px(22.0))
                            .text_color(p.alias_label_secondary)
                            .child(copy.t(self.guide.intro)),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .mx(px(style::guide::TABS_MARGIN.0))
                    .mb(px(style::guide::TABS_MARGIN.1))
                    .flex()
                    .p(px(2.0))
                    .rounded(px(radius::MD))
                    .bg(p.alias_interactive_bg_hover)
                    .child(tab(
                        copy.t("modeExplanation"),
                        PresetGuidePage::Explanation,
                        &self.focus[1].clone(),
                        self.page,
                        cx,
                    ))
                    .child(tab(
                        copy.t("howToUse"),
                        PresetGuidePage::Usage,
                        &self.focus[2].clone(),
                        self.page,
                        cx,
                    )),
            )
            .child(
                div()
                    .id(SharedString::from(format!("guide-panel-{index}")))
                    .track_focus(&self.focus[3])
                    .flex_1()
                    .min_h_0()
                    .child(dsh_ui_prelude::components::scroll_area(
                        ("guide-scroll", index),
                        &self.scroll[index],
                        Elevation::L2,
                        div()
                            .pl(px(28.0))
                            .pr(px(24.0))
                            .pb(px(24.0))
                            .child(panel_content),
                        cx,
                    )),
            )
    }
}
