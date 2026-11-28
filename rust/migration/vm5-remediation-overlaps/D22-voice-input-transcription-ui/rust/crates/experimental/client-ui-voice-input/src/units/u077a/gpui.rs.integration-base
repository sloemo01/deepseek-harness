//! Native GPUI render adapter for the typed voice-input presentation model.
//!
//! Behavior remains in the platform-neutral controllers; this module only maps
//! their exact view facts to GPUI elements and invokes injected events. It uses
//! no browser, WebView, DOM, or React compatibility layer.

use std::rc::Rc;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, AnyElement, App, Bounds, Context, Div, ElementId, Hsla, SharedString, Stateful, Window,
    div, point, px, relative, size,
};
use dsh_ui_prelude::icons::{Icon, icon};
use dsh_ui_prelude::{ActiveTheme, FocusRing};

use crate::units::u077a::{
    audio::WaveformBar,
    preparation::PreparationTone,
    view::{
        CaptureActionPresentation, CaptureContentPresentation, InputLevelPresentation,
        MicrophonePickerPresentation, PreparationCardPresentation, SelectOptionPresentation,
        SetupDialogPresentation, SourceChoicePresentation, VoiceIcon, VoiceInputPresentation,
        VoicePreferencesPresentation, css,
    },
};

/// Injected click actions for the composer voice control. The controller owns
/// what each click means; the renderer never branches on business state.
#[derive(Clone, Default)]
pub struct VoiceInputEvents {
    pub trigger: Option<Rc<dyn Fn()>>,
    pub cancel: Option<Rc<dyn Fn()>>,
    pub stop: Option<Rc<dyn Fn()>>,
    pub insert_pending: Option<Rc<dyn Fn()>>,
    pub retry: Option<Rc<dyn Fn()>>,
    pub dismiss_setup: Option<Rc<dyn Fn()>>,
    pub open_details: Option<Rc<dyn Fn()>>,
}

/// Tooltip content view used by GPUI's native tooltip seam.
pub struct TextTip(pub SharedString);
impl Render for TextTip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        div()
            .rounded(px(8.0))
            .max_w(px(360.0))
            .px(px(8.0))
            .py(px(4.0))
            .text_size(px(12.0))
            .line_height(px(18.0))
            .bg(palette.alias_tooltip_bg)
            .text_color(palette.alias_tooltip_label)
            .child(self.0.clone())
    }
}

fn voice_icon(kind: VoiceIcon, size: f32) -> Icon {
    match kind {
        VoiceIcon::MicrophoneOutline => icon("microphone-outline").size(size),
        VoiceIcon::CloseOutline => icon("close-outline").size(size),
        VoiceIcon::StopFill => icon("stop-fill").size(size),
        VoiceIcon::ChevronDownOutline => icon("chevron-down-outline").size(size),
    }
}

fn tone_color(tone: PreparationTone, cx: &App) -> Hsla {
    let palette = cx.theme().palette;
    match tone {
        PreparationTone::Done => palette.alias_state_success_primary.into(),
        PreparationTone::Error => palette.alias_state_error_primary.into(),
        PreparationTone::Idle => palette.alias_label_tertiary.into(),
        PreparationTone::Ongoing => palette.alias_state_warn_primary.into(),
    }
}

fn state_dot(tone: PreparationTone, cx: &App) -> Div {
    div()
        .flex_none()
        .size(px(8.0))
        .rounded_full()
        .bg(tone_color(tone, cx))
}

fn action_button(
    id: impl Into<ElementId>,
    label: &str,
    icon: Option<(VoiceIcon, f32)>,
    width: Option<f32>,
    disabled: bool,
    action: Option<Rc<dyn Fn()>>,
    cx: &App,
) -> Stateful<Div> {
    let palette = cx.theme().palette;
    let circular = width.is_some();
    let edge = width.unwrap_or(28.0);
    let mut control = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(edge))
        .rounded(px(if circular { edge / 2.0 } else { 6.0 }))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(palette.alias_label_primary)
        .when_some(icon, |control, (kind, size)| {
            control.child(voice_icon(kind, size))
        })
        .when(icon.is_none(), |control| {
            control.child(SharedString::from(label.to_owned()))
        });
    if circular {
        control = control.w(px(edge)).p(px(0.0)).bg(palette.specific_selector);
    } else {
        control = control.px(px(10.0));
    }
    if disabled || action.is_none() {
        return control.opacity(0.45);
    }
    let action = action.expect("action checked");
    let control = control.tab_index(0).cursor_pointer().focus_ring(cx);
    let control = if circular {
        control.hover(move |style| style.bg(palette.alias_interactive_bg_hover_solid))
    } else {
        control.hover(move |style| style.bg(palette.alias_interactive_bg_hover))
    };
    control
        .active(move |style| style.bg(palette.alias_interactive_bg_active))
        .on_click(move |_, _, _| action())
}

fn tooltip(text: String) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView {
    let text = SharedString::from(text);
    move |_, cx| cx.new(|_| TextTip(text.clone())).into()
}

/// Draw the exact 80-column, 640×40 waveform geometry scaled into its GPUI bounds.
pub fn render_waveform_bars(bars: &[WaveformBar], color: Hsla) -> impl IntoElement {
    let bars = bars.to_vec();
    gpui::canvas(
        move |_, _, _| (),
        move |bounds, (), window, _| {
            let scale_x = bounds.size.width / px(640.0);
            let scale_y = bounds.size.height / px(40.0);
            for bar in &bars {
                let x = bounds.origin.x + px(bar.x) * scale_x;
                let y1 = bounds.origin.y + px(bar.y1) * scale_y;
                let y2 = bounds.origin.y + px(bar.y2) * scale_y;
                let width = px(3.0) * scale_x;
                let top = y1.min(y2);
                let height = (y2 - y1).abs().max(px(1.0));
                window.paint_quad(gpui::fill(
                    Bounds::new(point(x - width / 2.0, top), size(width, height)),
                    color.opacity(bar.opacity),
                ));
            }
        },
    )
    .flex_1()
    .min_w(px(css::WAVEFORM_MIN_WIDTH))
    .h(px(css::WAVEFORM_HEIGHT))
}

/// Shared setup/unavailable dialog as a native overlay card. The embedding
/// layer supplies the modal layer; keyboard focus traversal remains shell-owned
/// just as the primitive Modal implementation is shell-owned in the TS package.
pub fn render_setup_dialog(
    presentation: &SetupDialogPresentation,
    dismiss: Option<Rc<dyn Fn()>>,
    open_details: Option<Rc<dyn Fn()>>,
    cx: &App,
) -> AnyElement {
    if !presentation.open {
        return div().into_any_element();
    }
    let palette = cx.theme().palette;
    let mut footer = div().flex().justify_end().gap(px(8.0)).child(action_button(
        "voice-setup-later",
        &presentation.later_label,
        None,
        None,
        false,
        dismiss.clone(),
        cx,
    ));
    if let Some(label) = &presentation.details_label {
        footer = footer.child(action_button(
            "voice-setup-details",
            label,
            None,
            None,
            false,
            open_details,
            cx,
        ));
    }
    let card = div()
        .w(px(420.0))
        .max_w(relative(0.9))
        .rounded(px(12.0))
        .border(px(0.5))
        .border_color(palette.alias_border_l2)
        .bg(palette.menu_surface_fill)
        .shadow(cx.theme().elevation_soft(palette.alias_border_l3))
        .p(px(16.0))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .text_size(px(15.0))
                .line_height(px(22.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(palette.alias_label_primary)
                .child(SharedString::from(presentation.title.clone())),
        )
        .child(
            div()
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(palette.alias_label_secondary)
                .child(SharedString::from(presentation.description.clone())),
        )
        .child(footer);
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(palette.alias_bg_mask_1)
        .child(card)
        .into_any_element()
}

/// Render the compact microphone trigger or expanded capture row.
pub fn render_voice_input(
    presentation: &VoiceInputPresentation,
    events: &VoiceInputEvents,
    cx: &App,
) -> AnyElement {
    match presentation {
        VoiceInputPresentation::Trigger(trigger) => {
            let mut button = action_button(
                "voice-input-trigger",
                &trigger.aria_label,
                Some((trigger.icon, 18.0)),
                Some(trigger.width_px),
                trigger.disabled,
                events.trigger.clone(),
                cx,
            );
            if trigger.tooltip_enabled {
                button = button.tooltip(tooltip(trigger.tooltip.clone()));
            }
            let mut root = div().relative().child(button);
            if trigger.setup_dialog.open {
                root = root.child(render_setup_dialog(
                    &trigger.setup_dialog,
                    events.dismiss_setup.clone(),
                    events.open_details.clone(),
                    cx,
                ));
            }
            root.into_any_element()
        }
        VoiceInputPresentation::Capture(row) => {
            let palette = cx.theme().palette;
            let content: AnyElement = match &row.content {
                CaptureContentPresentation::Waveform { bars, .. } => {
                    render_waveform_bars(bars, palette.alias_label_secondary.into())
                        .into_any_element()
                }
                CaptureContentPresentation::Status {
                    text,
                    ongoing,
                    font_px,
                    ..
                } => {
                    let mut status = div()
                        .flex()
                        .items_center()
                        .gap(px(css::ACTIVITY_MESSAGE_GAP))
                        .min_w_0()
                        .text_size(px(*font_px))
                        .text_color(palette.alias_label_secondary);
                    if *ongoing {
                        status = status.child(state_dot(PreparationTone::Ongoing, cx));
                    }
                    status
                        .child(SharedString::from(text.clone()))
                        .into_any_element()
                }
            };
            let mut element = div()
                .flex()
                .items_center()
                .gap(px(row.gap_px))
                .min_h(px(row.min_height_px))
                .child(action_button(
                    "voice-input-cancel",
                    &row.cancel_label,
                    Some((VoiceIcon::CloseOutline, 14.0)),
                    Some(css::ROUND_BUTTON_SIZE),
                    false,
                    events.cancel.clone(),
                    cx,
                ))
                .child(content);
            if let Some(action) = &row.trailing_action {
                let (id, label, icon, disabled, callback) = match action {
                    CaptureActionPresentation::Stop { label } => (
                        "voice-input-stop",
                        label.as_str(),
                        Some((VoiceIcon::StopFill, 14.0)),
                        false,
                        events.stop.clone(),
                    ),
                    CaptureActionPresentation::Insert { label } => (
                        "voice-input-insert",
                        label.as_str(),
                        None,
                        false,
                        events.insert_pending.clone(),
                    ),
                    CaptureActionPresentation::Retry { label, disabled } => (
                        "voice-input-retry",
                        label.as_str(),
                        Some((VoiceIcon::MicrophoneOutline, 18.0)),
                        *disabled,
                        events.retry.clone(),
                    ),
                };
                let width = (icon.is_some()).then_some(css::ROUND_BUTTON_SIZE);
                element = element.child(action_button(
                    id, label, icon, width, disabled, callback, cx,
                ));
            }
            element.into_any_element()
        }
    }
}

/// Events for a native replacement of the HTML select control.
#[derive(Clone, Default)]
pub struct NativeSelectEvents {
    pub toggle: Option<Rc<dyn Fn()>>,
    pub choose: Option<Rc<dyn Fn(String)>>,
}

/// Render a native select/menu pair. Menu visibility is owned by the adapter's
/// view state, while the rows and disabled/selected facts remain oracle-derived.
pub fn render_native_select(
    id: impl Into<ElementId>,
    selected_label: String,
    options: &[SelectOptionPresentation],
    disabled: bool,
    open: bool,
    events: &NativeSelectEvents,
    cx: &App,
) -> AnyElement {
    let palette = cx.theme().palette;
    let mut control = div()
        .id(id)
        .min_w(px(css::FIELD_CONTROL_MIN))
        .max_w(px(css::FIELD_CONTROL_MAX))
        .min_h(px(32.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .px(px(css::SELECT_PADDING_X))
        .py(px(css::SELECT_PADDING_Y))
        .rounded(px(css::SELECT_RADIUS))
        .border(px(0.5))
        .border_color(palette.alias_border_l3)
        .bg(palette.alias_bg_base)
        .text_size(px(13.0))
        .text_color(if disabled {
            palette.alias_label_tertiary
        } else {
            palette.alias_label_primary
        })
        .child(SharedString::from(selected_label))
        .child(voice_icon(VoiceIcon::ChevronDownOutline, 14.0));
    if !disabled {
        if let Some(toggle) = events.toggle.clone() {
            control = control
                .tab_index(0)
                .cursor_pointer()
                .focus_ring(cx)
                .on_click(move |_, _, _| toggle());
        }
    }
    let mut root = div().relative().child(control);
    if open && !disabled {
        let mut menu = div()
            .absolute()
            .top(px(34.0))
            .left_0()
            .right_0()
            .flex()
            .flex_col()
            .p(px(4.0))
            .rounded(px(6.0))
            .border(px(0.5))
            .border_color(palette.alias_border_l3)
            .bg(palette.menu_surface_fill)
            .shadow(cx.theme().elevation_soft(palette.alias_border_l3));
        for (index, option) in options.iter().enumerate() {
            let value = option.value.clone();
            let mut row = div()
                .id(SharedString::from(format!("voice-option-{index}")))
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(5.0))
                .text_size(px(13.0))
                .text_color(if option.disabled {
                    palette.alias_label_tertiary
                } else {
                    palette.alias_label_primary
                })
                .when(option.selected, |row| {
                    row.bg(palette.alias_interactive_bg_hover)
                })
                .child(SharedString::from(option.label.clone()));
            if !option.disabled {
                if let Some(choose) = events.choose.clone() {
                    row = row
                        .cursor_pointer()
                        .hover(move |style| style.bg(palette.alias_interactive_bg_hover))
                        .on_click(move |_, _, _| choose(value.clone()));
                }
            }
            menu = menu.child(row);
        }
        root = root.child(menu);
    }
    root.into_any_element()
}

fn meter_bars(meter: &InputLevelPresentation, cx: &App) -> Div {
    let palette = cx.theme().palette;
    let mut element = div()
        .flex()
        .items_end()
        .gap(px(css::INPUT_LEVEL_GAP))
        .h(px(css::INPUT_LEVEL_BAR_HEIGHT));
    for active in meter.active {
        element = element.child(
            div()
                .w(px(css::INPUT_LEVEL_BAR_WIDTH))
                .h(px(css::INPUT_LEVEL_BAR_HEIGHT))
                .rounded(px(css::INPUT_LEVEL_BAR_RADIUS))
                .bg(if active {
                    palette.alias_state_business_primary
                } else {
                    palette.alias_border_l3
                }),
        );
    }
    element
}

/// Render the microphone field, overlaid input-level meter, and adjacent error.
pub fn render_microphone_picker(
    presentation: &MicrophonePickerPresentation,
    menu_open: bool,
    events: &NativeSelectEvents,
    cx: &App,
) -> AnyElement {
    let palette = cx.theme().palette;
    let selected_label = presentation
        .options
        .iter()
        .find(|option| option.selected)
        .map(|option| option.label.clone())
        .unwrap_or_default();
    let mut field = div().relative().child(render_native_select(
        presentation.control_id,
        selected_label,
        &presentation.options,
        false,
        menu_open,
        events,
        cx,
    ));
    if let Some(meter) = &presentation.meter {
        field = field.child(
            div()
                .absolute()
                .right(px(css::DEVICE_METER_RIGHT))
                .top(px(10.0))
                .child(meter_bars(meter, cx)),
        );
    }
    let mut row = div()
        .flex()
        .items_center()
        .gap(px(presentation.row_gap_px))
        .child(
            div()
                .w(px(presentation.label_column_px))
                .flex_none()
                .text_size(px(13.0))
                .text_color(palette.alias_label_secondary)
                .child(SharedString::from(presentation.label.clone())),
        )
        .child(field);
    if let Some(error) = &presentation.error {
        row = row.child(
            div()
                .text_size(px(12.0))
                .text_color(palette.alias_state_error_primary)
                .child(SharedString::from(error.clone())),
        );
    }
    row.into_any_element()
}

/// Events for one provider preparation card.
#[derive(Clone, Default)]
pub struct PreparationCardEvents {
    pub toggle_disclosure: Option<Rc<dyn Fn()>>,
    pub toggle_source_menu: Option<Rc<dyn Fn()>>,
    pub choose_source: Option<Rc<dyn Fn(String)>>,
    pub prepare: Option<Rc<dyn Fn()>>,
    pub cancel: Option<Rc<dyn Fn()>>,
}

fn render_progress(progress: &crate::units::u077a::view::ProgressPresentation, cx: &App) -> Div {
    let palette = cx.theme().palette;
    let fraction = if progress.max == 0 {
        0.0
    } else {
        (progress.value as f32 / progress.max as f32).clamp(0.0, 1.0)
    };
    div()
        .w_full()
        .h(px(progress.height_px))
        .rounded_full()
        .bg(palette.alias_border_l1)
        .child(
            div()
                .h_full()
                .w(relative(fraction))
                .rounded_full()
                .bg(palette.alias_state_business_primary),
        )
}

fn source_options(choice: &SourceChoicePresentation) -> Vec<SelectOptionPresentation> {
    choice
        .options
        .iter()
        .map(|(value, label)| SelectOptionPresentation {
            value: value.clone(),
            label: label.clone(),
            disabled: false,
            selected: *value == choice.selected,
        })
        .collect()
}

/// Render one provider preparation card, including steps, failure guidance,
/// source selection, and prepare/cancel controls.
pub fn render_preparation_card(
    presentation: &PreparationCardPresentation,
    source_menu_open: bool,
    events: &PreparationCardEvents,
    cx: &App,
) -> AnyElement {
    let palette = cx.theme().palette;
    let mut card = div()
        .flex()
        .flex_col()
        .gap(px(css::PREPARATION_GAP))
        .my(px(css::PREPARATION_MARGIN_Y))
        .p(px(presentation.padding_px))
        .rounded(px(presentation.radius_px))
        .border(px(css::PREPARATION_BORDER))
        .border_color(palette.alias_border_l1)
        .text_size(px(css::PREPARATION_FONT))
        .child(
            div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(palette.alias_label_primary)
                .child(SharedString::from(presentation.provider_name.clone())),
        );

    if let Some(estimate) = &presentation.setup_estimate {
        let mut rows = div().flex().flex_col().gap(px(4.0));
        for (name, value) in &estimate.rows {
            rows = rows.child(
                div()
                    .flex()
                    .gap(px(css::SETUP_ESTIMATE_ROW_GAP))
                    .child(
                        div()
                            .w(px(css::SETUP_ESTIMATE_DT_WIDTH))
                            .text_color(palette.alias_label_tertiary)
                            .child(SharedString::from(name.clone())),
                    )
                    .child(SharedString::from(value.clone())),
            );
        }
        card = card.child(
            div()
                .flex()
                .flex_col()
                .gap(px(css::SETUP_ESTIMATE_GAP))
                .p(px(css::SETUP_ESTIMATE_PADDING))
                .rounded(px(css::SETUP_ESTIMATE_RADIUS))
                .bg(palette.alias_bg_layer_1)
                .child(SharedString::from(estimate.intro.clone()))
                .child(rows)
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(palette.alias_label_tertiary)
                        .child(SharedString::from(estimate.note.clone())),
                ),
        );
    }

    let disclosure = &presentation.disclosure;
    let mut summary = div()
        .id(SharedString::from(format!(
            "voice-preparation-disclosure-{}",
            presentation.provider_id
        )))
        .flex()
        .items_center()
        .gap(px(css::SUMMARY_GAP))
        .min_h(px(css::SUMMARY_MIN_HEIGHT))
        .child(state_dot(disclosure.tone, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(SharedString::from(disclosure.title.clone())),
        )
        .child(
            div()
                .text_size(px(css::METRIC_FONT))
                .text_color(palette.alias_label_tertiary)
                .child(SharedString::from(disclosure.collapsed_metric.clone())),
        );
    if disclosure.chevron {
        summary = summary.child(voice_icon(VoiceIcon::ChevronDownOutline, 14.0));
    }
    if disclosure.expandable {
        if let Some(toggle) = events.toggle_disclosure.clone() {
            summary = summary
                .cursor_pointer()
                .hover(move |style| style.bg(palette.alias_interactive_bg_hover))
                .on_click(move |_, _, _| toggle());
        }
    }
    card = card.child(summary);

    if disclosure.open {
        let mut steps = div()
            .flex()
            .flex_col()
            .gap(px(css::STEPS_GAP))
            .pt(px(css::STEPS_PADDING_TOP))
            .pb(px(css::STEPS_PADDING_BOTTOM));
        for step in &disclosure.steps {
            let mut detail = div()
                .flex()
                .flex_col()
                .gap(px(css::STEP_PROGRESS_GAP))
                .child(SharedString::from(step.label.clone()));
            if let Some(active) = &step.active_detail {
                detail = detail.child(
                    div()
                        .text_size(px(css::STEP_DETAIL_FONT))
                        .text_color(palette.alias_label_tertiary)
                        .child(SharedString::from(active.metric.clone())),
                );
                if let Some(progress) = &active.progress {
                    detail = detail.child(render_progress(progress, cx));
                }
                if let Some(resource) = &active.resource {
                    detail = detail.child(
                        div()
                            .text_size(px(css::STEP_DETAIL_FONT))
                            .text_color(palette.alias_label_tertiary)
                            .child(SharedString::from(resource.clone())),
                    );
                }
            }
            steps = steps.child(
                div()
                    .flex()
                    .gap(px(css::STEP_GAP))
                    .min_h(px(css::STEP_LINE_HEIGHT))
                    .child(state_dot(step.tone, cx))
                    .child(detail),
            );
        }
        card = card.child(steps);
    } else if let Some(progress) = &presentation.collapsed_progress {
        card = card.child(render_progress(progress, cx));
    }

    if !presentation.failure_lines.is_empty() {
        let mut failure = div().flex().flex_col().gap(px(3.0));
        for (index, line) in presentation.failure_lines.iter().enumerate() {
            failure = failure.child(
                div()
                    .text_size(px(if index == 0 { 13.0 } else { 11.0 }))
                    .text_color(if index == 0 {
                        palette.alias_state_error_primary
                    } else {
                        palette.alias_label_secondary
                    })
                    .child(SharedString::from(line.clone())),
            );
        }
        card = card.child(failure);
    }

    if let Some(choice) = &presentation.source_choice {
        let selected = choice
            .options
            .iter()
            .find(|(value, _)| *value == choice.selected)
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| {
                choice
                    .options
                    .first()
                    .map(|(_, l)| l.clone())
                    .unwrap_or_default()
            });
        card = card.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_color(palette.alias_label_secondary)
                        .child(SharedString::from(choice.label.clone())),
                )
                .child(render_native_select(
                    SharedString::from(format!("voice-source-{}", presentation.provider_id)),
                    selected,
                    &source_options(choice),
                    choice.disabled,
                    source_menu_open,
                    &NativeSelectEvents {
                        toggle: events.toggle_source_menu.clone(),
                        choose: events.choose_source.clone(),
                    },
                    cx,
                ))
                .child(
                    div()
                        .text_size(px(css::METRIC_FONT))
                        .text_color(palette.alias_label_tertiary)
                        .child(SharedString::from(choice.help.clone())),
                ),
        );
    }

    let mut actions = div().flex().gap(px(css::ACTIONS_GAP));
    if let Some(prepare) = &presentation.prepare {
        actions = actions.child(action_button(
            SharedString::from(format!("voice-prepare-{}", presentation.provider_id)),
            &prepare.label,
            None,
            None,
            prepare.disabled,
            events.prepare.clone(),
            cx,
        ));
    }
    if let Some(cancel) = &presentation.cancel {
        actions = actions.child(action_button(
            SharedString::from(format!("voice-cancel-prepare-{}", presentation.provider_id)),
            &cancel.label,
            None,
            None,
            cancel.disabled,
            events.cancel.clone(),
            cx,
        ));
    }
    card = card.child(actions);

    if let Some(error) = &presentation.command_error {
        card = card.child(
            div()
                .text_color(palette.alias_state_error_primary)
                .child(SharedString::from(error.clone())),
        );
    }
    card.into_any_element()
}

/// Events for provider/language preference selects.
#[derive(Clone, Default)]
pub struct VoicePreferencesEvents {
    pub toggle_provider_menu: Option<Rc<dyn Fn()>>,
    pub choose_provider: Option<Rc<dyn Fn(String)>>,
    pub toggle_language_menu: Option<Rc<dyn Fn()>>,
    pub choose_language: Option<Rc<dyn Fn(String)>>,
}

/// Render provider and language preferences in Host catalog order.
pub fn render_voice_preferences(
    presentation: &VoicePreferencesPresentation,
    provider_menu_open: bool,
    language_menu_open: bool,
    events: &VoicePreferencesEvents,
    cx: &App,
) -> AnyElement {
    let palette = cx.theme().palette;
    let provider_options: Vec<_> = presentation
        .provider_options
        .iter()
        .map(|(value, label)| SelectOptionPresentation {
            value: value.clone(),
            label: label.clone(),
            disabled: false,
            selected: *value == presentation.selected_provider,
        })
        .collect();
    let language_options: Vec<_> = presentation
        .language_options
        .iter()
        .map(|(value, label)| SelectOptionPresentation {
            value: value.clone(),
            label: label.clone(),
            disabled: false,
            selected: *value == presentation.selected_language,
        })
        .collect();
    let provider_label = provider_options
        .iter()
        .find(|option| option.selected)
        .map(|option| option.label.clone())
        .unwrap_or_default();
    let language_label = language_options
        .iter()
        .find(|option| option.selected)
        .map(|option| option.label.clone())
        .unwrap_or_default();
    div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(css::PREFERENCES_GAP))
        .my(px(css::PREFERENCES_MARGIN_Y))
        .child(
            div()
                .w(px(css::FIELD_LABEL_COLUMN))
                .text_color(palette.alias_label_secondary)
                .child(SharedString::from(presentation.provider_label.clone())),
        )
        .child(render_native_select(
            "voice-provider-select",
            provider_label,
            &provider_options,
            presentation.disabled,
            provider_menu_open,
            &NativeSelectEvents {
                toggle: events.toggle_provider_menu.clone(),
                choose: events.choose_provider.clone(),
            },
            cx,
        ))
        .child(
            div()
                .w(px(css::FIELD_LABEL_COLUMN))
                .text_color(palette.alias_label_secondary)
                .child(SharedString::from(presentation.language_label.clone())),
        )
        .child(render_native_select(
            "voice-language-select",
            language_label,
            &language_options,
            presentation.disabled,
            language_menu_open,
            &NativeSelectEvents {
                toggle: events.toggle_language_menu.clone(),
                choose: events.choose_language.clone(),
            },
            cx,
        ))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(palette.alias_label_tertiary)
                .child(SharedString::from(presentation.location_copy.clone())),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_choice_maps_selected_and_options_without_reordering() {
        let choice = SourceChoicePresentation {
            label: "Download source".into(),
            selected: "https://hf-mirror.com".into(),
            disabled: false,
            options: vec![
                (String::new(), "Automatic".into()),
                ("https://hf-mirror.com".into(), "Mirror".into()),
            ],
            help: "help".into(),
        };
        let options = source_options(&choice);
        assert_eq!(options.len(), 2);
        assert!(!options[0].selected);
        assert!(options[1].selected);
    }
}
