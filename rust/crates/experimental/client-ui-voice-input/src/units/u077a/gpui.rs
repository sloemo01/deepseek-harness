//! GPUI render adapter for the voice-input presentation model.
//!
//! This module intentionally contains no capture, Remote, draft, or mount
//! business rule. It renders [`VoiceInputPresentation`] exactly as native GPUI
//! controls and emits semantic events; composition code routes those events to
//! [`crate::units::u077a::runtime::VoiceInputRuntime`] and rebuilds the model
//! from readiness, locale, and waveform state.

use dsh_ui_prelude::gpui::{
    AnyElement, Bounds, Context, Div, EventEmitter, FocusHandle, Hsla, KeyDownEvent, MouseButton,
    Render, SharedString, Stateful, Window, anchored, canvas, deferred, div, fill, point,
    prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, FocusRing, icon, metrics::radius};

use crate::units::u077a::view::{
    CaptureActionPresentation, CaptureContentPresentation, CaptureRowPresentation,
    SetupDialogPresentation, TriggerPresentation, VoiceInputPresentation,
};

/// Semantic interaction emitted by the native voice controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VoiceInputEvent {
    Trigger,
    Cancel,
    Stop,
    InsertPending,
    Retry,
    DismissSetup,
    OpenSetupDetails,
}

/// Compact product tooltip used by the microphone trigger.
pub struct VoiceTextTooltip(pub SharedString);
impl Render for VoiceTextTooltip {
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

/// Focus ownership inside the setup modal. Order follows the oracle DOM:
/// header close, footer later, footer details; Tab wraps at both edges.
#[derive(Clone)]
struct VoiceSetupFocus {
    close: FocusHandle,
    later: FocusHandle,
    details: FocusHandle,
}

/// Native GPUI occupant for the compact microphone trigger and expanded
/// capture/transcription/feedback row.
pub struct VoiceInputView {
    presentation: VoiceInputPresentation,
    setup_focus: VoiceSetupFocus,
    setup_focused: bool,
}

impl VoiceInputView {
    pub fn new(presentation: VoiceInputPresentation, cx: &mut Context<Self>) -> Self {
        Self {
            presentation,
            setup_focus: VoiceSetupFocus {
                close: cx.focus_handle().tab_stop(true),
                later: cx.focus_handle().tab_stop(true),
                details: cx.focus_handle().tab_stop(true),
            },
            setup_focused: false,
        }
    }
    pub fn presentation(&self) -> &VoiceInputPresentation {
        &self.presentation
    }
    pub fn replace_presentation(
        &mut self,
        presentation: VoiceInputPresentation,
        cx: &mut Context<Self>,
    ) {
        self.presentation = presentation;
        cx.notify();
    }

    fn focus_setup_neighbor(&self, shift: bool, details: bool, window: &mut Window) {
        let mut handles = vec![&self.setup_focus.close, &self.setup_focus.later];
        if details {
            handles.push(&self.setup_focus.details);
        }
        let focused = handles
            .iter()
            .position(|handle| handle.is_focused(window))
            .unwrap_or(if shift { 0 } else { handles.len() - 1 });
        let next = if shift {
            (focused + handles.len() - 1) % handles.len()
        } else {
            (focused + 1) % handles.len()
        };
        handles[next].focus(window);
    }

    fn emit(&mut self, event: VoiceInputEvent, cx: &mut Context<Self>) {
        cx.emit(event);
        cx.notify();
    }
}
impl EventEmitter<VoiceInputEvent> for VoiceInputView {}

fn trigger_control(
    trigger: &TriggerPresentation,
    cx: &mut Context<VoiceInputView>,
) -> Stateful<Div> {
    let palette = cx.theme().palette;
    let mut control = div()
        .id("voice-input-trigger")
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(trigger.width_px))
        .h(px(28.0))
        .rounded(px(radius::SM))
        .text_color(palette.alias_label_secondary);
    if trigger.disabled {
        control = control.opacity(0.4);
    } else {
        control = control
            .cursor_pointer()
            .focusable()
            .tab_index(0)
            .focus_ring(cx)
            .hover(move |style| style.bg(palette.alias_interactive_bg_hover))
            .on_mouse_down(MouseButton::Left, {
                let prevent_default = trigger.prevent_default_on_mouse_down;
                move |_, window, _| {
                    if prevent_default {
                        window.prevent_default();
                    }
                }
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.emit(VoiceInputEvent::Trigger, cx);
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    this.emit(VoiceInputEvent::Trigger, cx);
                }
            }));
    }
    if trigger.tooltip_enabled {
        let label: SharedString = trigger.tooltip.clone().into();
        control = control.tooltip(move |_, cx| cx.new(|_| VoiceTextTooltip(label.clone())).into());
    }
    control.child(icon("microphone-outline").size(18.0))
}

fn round_icon_button(
    id: &'static str,
    glyph: &'static str,
    icon_size: f32,
    event: VoiceInputEvent,
    enabled: bool,
    focus: Option<FocusHandle>,
    cx: &mut Context<VoiceInputView>,
) -> Stateful<Div> {
    let palette = cx.theme().palette;
    let mut control = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(32.0))
        .rounded(px(16.0))
        .text_color(palette.alias_label_secondary);
    if let Some(focus) = focus {
        control = control.track_focus(&focus);
    }
    if !enabled {
        return control.opacity(0.4).child(icon(glyph).size(icon_size));
    }
    control
        .cursor_pointer()
        .focusable()
        .tab_index(0)
        .focus_ring(cx)
        .hover(move |style| style.bg(palette.alias_interactive_bg_hover))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.emit(event, cx);
        }))
        .on_key_down(cx.listener(move |this, key: &KeyDownEvent, _, cx| {
            if !key.is_held && matches!(key.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                this.emit(event, cx);
            }
        }))
        .child(icon(glyph).size(icon_size))
}

fn waveform(bars: Vec<crate::units::u077a::audio::WaveformBar>, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let x_scale = bounds.size.width / px(640.0);
            let y_scale = bounds.size.height / px(40.0);
            for bar in &bars {
                let center_x = bounds.origin.x + px(bar.x) * x_scale;
                let y1 = bounds.origin.y + px(bar.y1) * y_scale;
                let y2 = bounds.origin.y + px(bar.y2) * y_scale;
                let half_width = px(1.5) * x_scale;
                window.paint_quad(fill(
                    Bounds::from_corners(
                        point(center_x - half_width, y1),
                        point(center_x + half_width, y2),
                    ),
                    color.opacity(bar.opacity),
                ));
            }
        },
    )
    .h(px(24.0))
    .min_w(px(24.0))
    .flex_1()
}

fn status_content(
    text: String,
    title: String,
    ongoing: bool,
    cx: &mut Context<VoiceInputView>,
) -> AnyElement {
    let palette = cx.theme().palette;
    let mut row = div()
        .id("voice-input-activity-message")
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(px(8.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(if ongoing {
            palette.alias_label_secondary
        } else {
            palette.alias_state_error_primary
        });
    if ongoing {
        row = row.child(
            div()
                .flex_none()
                .size(px(6.0))
                .rounded(px(3.0))
                .bg(palette.alias_state_business_primary),
        );
    }
    if !title.is_empty() {
        let label: SharedString = title.into();
        row = row.tooltip(move |_, cx| cx.new(|_| VoiceTextTooltip(label.clone())).into());
    }
    row.child(
        div()
            .min_w_0()
            .overflow_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
            .child(text),
    )
    .into_any_element()
}

fn capture_row(row: &CaptureRowPresentation, cx: &mut Context<VoiceInputView>) -> Stateful<Div> {
    let palette = cx.theme().palette;
    let content = match &row.content {
        CaptureContentPresentation::Waveform { bars, .. } => {
            waveform(bars.clone(), palette.alias_label_secondary.into()).into_any_element()
        }
        CaptureContentPresentation::Status {
            text,
            title,
            ongoing,
            ..
        } => status_content(text.clone(), title.clone(), *ongoing, cx),
    };
    let mut element = div()
        .id("voice-input-capture-row")
        .w_full()
        .min_h(px(row.min_height_px))
        .flex()
        .items_center()
        .gap(px(row.gap_px))
        .on_key_down(cx.listener(|this, key: &KeyDownEvent, _, cx| {
            if key.keystroke.key == "escape" && !key.is_held {
                cx.stop_propagation();
                this.emit(VoiceInputEvent::Cancel, cx);
            }
        }))
        .child(round_icon_button(
            "voice-input-cancel",
            "close-outline",
            14.0,
            VoiceInputEvent::Cancel,
            true,
            None,
            cx,
        ))
        .child(content);
    if let Some(action) = &row.trailing_action {
        match action {
            CaptureActionPresentation::Stop { .. } => {
                element = element.child(round_icon_button(
                    "voice-input-stop",
                    "stop-fill",
                    14.0,
                    VoiceInputEvent::Stop,
                    true,
                    None,
                    cx,
                ));
            }
            CaptureActionPresentation::Insert { label } => {
                element = element.child(
                    div()
                        .id("voice-input-insert-pending")
                        .flex_none()
                        .h(px(28.0))
                        .px(px(10.0))
                        .rounded(px(radius::SM))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.0))
                        .text_color(palette.alias_label_primary)
                        .cursor_pointer()
                        .focusable()
                        .tab_index(0)
                        .focus_ring(cx)
                        .hover(move |style| style.bg(palette.alias_interactive_bg_hover))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.emit(VoiceInputEvent::InsertPending, cx);
                        }))
                        .child(label.clone()),
                );
            }
            CaptureActionPresentation::Retry { disabled, .. } => {
                element = element.child(round_icon_button(
                    "voice-input-retry",
                    "microphone-outline",
                    18.0,
                    VoiceInputEvent::Retry,
                    !disabled,
                    None,
                    cx,
                ));
            }
        }
    }
    element
}

fn dialog_button(
    id: &'static str,
    label: String,
    primary: bool,
    event: VoiceInputEvent,
    focus: FocusHandle,
    cx: &mut Context<VoiceInputView>,
) -> Stateful<Div> {
    let palette = cx.theme().palette;
    let (ink, fill_color, hover) = if primary {
        (
            palette.alias_label_primary_foreground,
            Hsla::from(palette.alias_button_primary_fill),
            palette.alias_button_primary_hover,
        )
    } else {
        (
            palette.alias_label_primary.into(),
            gpui_transparent(),
            palette.alias_interactive_bg_hover,
        )
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(32.0))
        .px(px(14.0))
        .rounded(px(radius::SM))
        .text_size(px(13.0))
        .text_color(ink)
        .bg(fill_color)
        .cursor_pointer()
        .track_focus(&focus)
        .focusable()
        .tab_index(0)
        .focus_ring(cx)
        .hover(move |style| style.bg(hover))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.emit(event, cx);
        }))
        .on_key_down(cx.listener(move |this, key: &KeyDownEvent, _, cx| {
            if !key.is_held && matches!(key.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                this.emit(event, cx);
            }
        }))
        .child(label)
}

fn gpui_transparent() -> Hsla {
    dsh_ui_prelude::gpui::transparent_black().into()
}

fn setup_dialog(
    dialog: &SetupDialogPresentation,
    focus: VoiceSetupFocus,
    cx: &mut Context<VoiceInputView>,
) -> AnyElement {
    let palette = cx.theme().palette;
    let mut footer = div()
        .flex()
        .flex_row()
        .justify_end()
        .gap(px(8.0))
        .child(dialog_button(
            "voice-setup-later",
            dialog.later_label.clone(),
            false,
            VoiceInputEvent::DismissSetup,
            focus.later.clone(),
            cx,
        ));
    if let Some(label) = &dialog.details_label {
        footer = footer.child(dialog_button(
            "voice-setup-details",
            label.clone(),
            true,
            VoiceInputEvent::OpenSetupDetails,
            focus.details.clone(),
            cx,
        ));
    }
    let panel = div()
        .id("voice-setup-dialog")
        .w(px(380.0))
        .max_w_full()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .p(px(24.0))
        .on_click(|_, _, cx| cx.stop_propagation())
        .on_key_down({
            let details = dialog.details_label.is_some();
            cx.listener(move |this, key: &KeyDownEvent, window, cx| {
                if key.keystroke.key == "tab" && !key.is_held {
                    cx.stop_propagation();
                    this.focus_setup_neighbor(key.keystroke.modifiers.shift, details, window);
                }
            })
        })
        .rounded(px(radius::PANEL))
        .bg(palette.alias_bg_layer_2)
        .text_color(palette.alias_label_primary)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(16.0))
                        .line_height(px(24.0))
                        .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
                        .child(dialog.title.clone()),
                )
                .child(round_icon_button(
                    "voice-setup-close",
                    "close-outline",
                    14.0,
                    VoiceInputEvent::DismissSetup,
                    true,
                    Some(focus.close.clone()),
                    cx,
                )),
        )
        .child(
            div()
                .text_size(px(14.0))
                .line_height(px(22.0))
                .child(dialog.description.clone()),
        )
        .child(footer)
        .into_any_element();
    deferred(
        anchored().child(
            div()
                .id("voice-setup-modal")
                .occlude()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(palette.alias_bg_mask_1)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.emit(VoiceInputEvent::DismissSetup, cx);
                }))
                .on_key_down(cx.listener(|this, key: &KeyDownEvent, _, cx| {
                    if key.keystroke.key == "escape" && !key.is_held {
                        cx.stop_propagation();
                        this.emit(VoiceInputEvent::DismissSetup, cx);
                    }
                }))
                .child(panel),
        ),
    )
    .with_priority(2)
    .into_any_element()
}

impl Render for VoiceInputView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match &self.presentation {
            VoiceInputPresentation::Trigger(trigger) => {
                if trigger.setup_dialog.open {
                    if !self.setup_focused {
                        self.setup_focused = true;
                        let focus = if trigger.setup_dialog.details_label.is_some() {
                            self.setup_focus.details.clone()
                        } else {
                            self.setup_focus.close.clone()
                        };
                        window.defer(cx, move |window, _| focus.focus(window));
                    }
                } else {
                    self.setup_focused = false;
                }
                let mut root = div().flex_none().child(trigger_control(trigger, cx));
                if trigger.setup_dialog.open {
                    root = root.child(setup_dialog(
                        &trigger.setup_dialog,
                        self.setup_focus.clone(),
                        cx,
                    ));
                }
                root.into_any_element()
            }
            VoiceInputPresentation::Capture(row) => {
                self.setup_focused = false;
                capture_row(row, cx).into_any_element()
            }
        }
    }
}
