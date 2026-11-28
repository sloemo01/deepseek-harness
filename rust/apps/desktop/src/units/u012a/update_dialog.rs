//! Shell-owned update confirmation dialog (`renderer/update-dialog.js` and
//! `renderer/update-dialog.css`).
//!
//! Copy, choices, revisions, and actions remain supplied by the owning shell.
//! This module owns only presentation interaction: revision acceptance,
//! cancellation on Escape/close, one in-flight response, busy rendering, the
//! technical-details disclosure, focus rotation, scroll reset, and the 150 ms
//! visibility fade.

use std::time::{Duration, Instant};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_ui_prelude::gpui::{
    Animation, AnimationExt, ClickEvent, Context, EventEmitter, FocusHandle, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, KeyUpEvent, ParentElement, Render, ScrollHandle,
    StatefulInteractiveElement, Styled, Transformation, Window, div, point, px, radians, svg,
};
use dsh_ui_prelude::icons::{IconWeight, icon_asset_path};
use dsh_ui_prelude::metrics::motion;
use dsh_ui_prelude::{ActiveTheme, FluentBuilder, InputModality};

use super::assets::{UPDATE_CLOSE_ASSET, UPDATE_SPINNER_ASSET};

/// Main-owned display state for one update confirmation. Field names keep the
/// camelCase wire shape used by the isolated renderer bridge.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", crate = "dsh_prelude::serde")]
pub struct UpdateDialogView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busy_button: Option<usize>,
    pub revision: u64,
    pub locale: String,
    pub title: String,
    pub message: String,
    pub detail: String,
    pub buttons: Vec<String>,
    pub cancel_id: usize,
    pub close_label: String,
    pub technical_details: String,
    pub technical_details_label: String,
}

/// A user response emitted to the shell. The shell remains responsible for
/// stale-revision rejection and for telling the view when a response failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UpdateDialogResponse {
    pub revision: u64,
    pub index: usize,
}

/// Result of applying one shell publication.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdateDialogApplyOutcome {
    Hidden,
    IgnoredStaleRevision,
    Applied,
}

/// DOM-independent interaction state. This is deliberately small and testable;
/// the GPUI entity below only adds focus, scroll, animation, and event emission.
#[derive(Clone, Debug, Default)]
pub struct UpdateDialogInteraction {
    view: Option<UpdateDialogView>,
    responding: bool,
    visible: bool,
    details_open: bool,
}

impl UpdateDialogInteraction {
    /// Apply the newest shell state. `None` starts the fade-out but retains the
    /// last content so the disappearing frame does not blank early.
    pub fn apply(&mut self, state: Option<UpdateDialogView>) -> UpdateDialogApplyOutcome {
        let Some(state) = state else {
            self.responding = true;
            self.visible = false;
            return UpdateDialogApplyOutcome::Hidden;
        };
        if self
            .view
            .as_ref()
            .is_some_and(|current| state.revision <= current.revision)
        {
            return UpdateDialogApplyOutcome::IgnoredStaleRevision;
        }
        self.responding = false;
        self.visible = true;
        self.details_open = false;
        self.view = Some(state);
        UpdateDialogApplyOutcome::Applied
    }

    /// Attempt a response. Escape and close both pass the shell-provided
    /// cancellation index here, so neither can accidentally accept a prompt.
    pub fn respond(&mut self, index: usize) -> Option<UpdateDialogResponse> {
        let view = self.view.as_ref()?;
        if self.responding || view.busy_button.is_some() {
            return None;
        }
        self.responding = true;
        Some(UpdateDialogResponse {
            revision: view.revision,
            index,
        })
    }

    /// The browser promise rejection path only re-arms input; it never chooses
    /// or retries a response by itself.
    pub fn response_rejected(&mut self) {
        self.responding = false;
    }

    pub fn toggle_details(&mut self) {
        if self
            .view
            .as_ref()
            .is_some_and(|view| !view.technical_details.is_empty())
        {
            self.details_open = !self.details_open;
        }
    }

    pub fn view(&self) -> Option<&UpdateDialogView> {
        self.view.as_ref()
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn is_responding(&self) -> bool {
        self.responding
    }

    pub fn details_open(&self) -> bool {
        self.details_open
    }
}

#[derive(Clone, Copy, Debug)]
struct Fade {
    visible: bool,
    value: f32,
    from: f32,
    started: Instant,
}

impl Default for Fade {
    fn default() -> Self {
        Self {
            visible: false,
            value: 0.0,
            from: 0.0,
            started: Instant::now(),
        }
    }
}

impl Fade {
    const DURATION: Duration = Duration::from_millis(150);
    /// CSS `ease` is `cubic-bezier(0.25, 0.1, 0.25, 1)`.
    const EASE: (f32, f32, f32, f32) = (0.25, 0.1, 0.25, 1.0);

    fn set_visible(&mut self, visible: bool, reduced_motion: bool) {
        if self.visible == visible {
            return;
        }
        self.value = self.opacity_at(Instant::now(), reduced_motion).0;
        self.from = self.value;
        self.visible = visible;
        self.started = Instant::now();
        if reduced_motion {
            self.value = f32::from(u8::from(visible));
            self.from = self.value;
        }
    }

    fn opacity_at(&self, now: Instant, reduced_motion: bool) -> (f32, bool) {
        let target = f32::from(u8::from(self.visible));
        if reduced_motion || self.value == target {
            return (target, false);
        }
        let progress = (now.duration_since(self.started).as_secs_f32()
            / Self::DURATION.as_secs_f32())
        .clamp(0.0, 1.0);
        let eased = motion::cubic_bezier(Self::EASE, progress);
        let value = self.from + (target - self.from) * eased;
        (value, progress < 1.0)
    }
}

/// Native GPUI update dialog. Mount this entity in the shell-owned update
/// surface; subscribe to [`UpdateDialogResponse`] for all privileged actions.
pub struct UpdateDialog {
    interaction: UpdateDialogInteraction,
    dialog_focus: FocusHandle,
    close_focus: FocusHandle,
    summary_focus: FocusHandle,
    technical_focus: FocusHandle,
    action_focus: Vec<FocusHandle>,
    scroll: ScrollHandle,
    technical_scroll: ScrollHandle,
    fade: Fade,
    reduced_motion: bool,
    close_space_armed: bool,
    summary_space_armed: bool,
    action_space_armed: Vec<bool>,
}

impl EventEmitter<UpdateDialogResponse> for UpdateDialog {}

impl UpdateDialog {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            interaction: UpdateDialogInteraction::default(),
            dialog_focus: cx.focus_handle().tab_index(-1).tab_stop(false),
            close_focus: cx.focus_handle().tab_stop(true),
            summary_focus: cx.focus_handle().tab_stop(true),
            technical_focus: cx.focus_handle().tab_stop(true),
            action_focus: Vec::new(),
            scroll: ScrollHandle::new(),
            technical_scroll: ScrollHandle::new(),
            fade: Fade::default(),
            reduced_motion: false,
            close_space_armed: false,
            summary_space_armed: false,
            action_space_armed: Vec::new(),
        }
    }

    /// Apply shell state, update the native window title, reset both scroll
    /// regions to the top, collapse details, and focus the dialog exactly as
    /// the browser document did for every accepted revision.
    pub fn apply_state(
        &mut self,
        state: Option<UpdateDialogView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> UpdateDialogApplyOutcome {
        let title = state.as_ref().map(|state| state.title.clone());
        let button_count = state.as_ref().map_or(0, |state| state.buttons.len());
        let outcome = self.interaction.apply(state);
        match outcome {
            UpdateDialogApplyOutcome::Applied => {
                while self.action_focus.len() < button_count {
                    self.action_focus.push(cx.focus_handle().tab_stop(true));
                }
                self.close_space_armed = false;
                self.summary_space_armed = false;
                self.action_space_armed.clear();
                self.action_space_armed.resize(button_count, false);
                if let Some(title) = title {
                    window.set_window_title(&title);
                }
                self.scroll.set_offset(point(px(0.0), px(0.0)));
                self.technical_scroll.set_offset(point(px(0.0), px(0.0)));
                self.fade.set_visible(true, self.reduced_motion);
                self.dialog_focus.focus(window);
            }
            UpdateDialogApplyOutcome::Hidden => {
                self.fade.set_visible(false, self.reduced_motion);
            }
            UpdateDialogApplyOutcome::IgnoredStaleRevision => {}
        }
        cx.notify();
        outcome
    }

    /// Platform reduced-motion state. When enabled every fade and spinner is static.
    pub fn set_reduced_motion(&mut self, reduced_motion: bool, cx: &mut Context<Self>) {
        if self.reduced_motion != reduced_motion {
            self.reduced_motion = reduced_motion;
            cx.notify();
        }
    }

    pub fn interaction(&self) -> &UpdateDialogInteraction {
        &self.interaction
    }

    /// Re-arm controls after the shell-owned response operation rejects.
    pub fn response_rejected(&mut self, cx: &mut Context<Self>) {
        self.interaction.response_rejected();
        cx.notify();
    }

    fn respond(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(response) = self.interaction.respond(index) {
            cx.emit(response);
            cx.notify();
        }
    }

    fn toggle_details(&mut self, cx: &mut Context<Self>) {
        self.interaction.toggle_details();
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                if let Some(view) = self.interaction.view() {
                    window.prevent_default();
                    cx.stop_propagation();
                    self.respond(view.cancel_id, cx);
                }
            }
            "tab" => {
                window.prevent_default();
                cx.stop_propagation();
                InputModality::set(cx, InputModality::Keyboard);
                self.cycle_focus(event.keystroke.modifiers.shift, window, cx);
            }
            _ => {}
        }
    }

    fn cycle_focus(&mut self, backward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.interaction.view() else {
            return;
        };
        let busy = view.busy_button.is_some();
        let mut controls = Vec::new();
        if !busy {
            controls.push(self.close_focus.clone());
        }
        if !view.technical_details.is_empty() {
            controls.push(self.summary_focus.clone());
            if self.interaction.details_open() {
                controls.push(self.technical_focus.clone());
            }
        }
        if !busy {
            controls.extend(self.action_focus.iter().take(view.buttons.len()).cloned());
        }
        if controls.is_empty() {
            return;
        }
        let current = window
            .focused(cx)
            .and_then(|focused| controls.iter().position(|handle| handle == &focused));
        let next = match current {
            None => {
                if backward {
                    controls.len() - 1
                } else {
                    0
                }
            }
            Some(current) => {
                if backward {
                    (current + controls.len() - 1) % controls.len()
                } else {
                    (current + 1) % controls.len()
                }
            }
        };
        window.focus(&controls[next]);
    }

    fn activation_key(event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match event.keystroke.key.as_str() {
            // HTML buttons activate Enter on key-down, including repeats. Space
            // is consumed here but activates on key-up.
            "enter" => {
                InputModality::set(cx, InputModality::Keyboard);
                window.prevent_default();
                cx.stop_propagation();
                true
            }
            "space" => {
                InputModality::set(cx, InputModality::Keyboard);
                window.prevent_default();
                cx.stop_propagation();
                false
            }
            _ => false,
        }
    }

    fn activation_key_up(event: &KeyUpEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if event.keystroke.key == "space" {
            window.prevent_default();
            cx.stop_propagation();
            true
        } else {
            false
        }
    }
}

impl Render for UpdateDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (opacity, animating) = self.fade.opacity_at(Instant::now(), self.reduced_motion);
        if animating {
            window.request_animation_frame();
        }
        let viewport = window.viewport_size();
        let theme = cx.theme();
        let palette = theme.palette;
        let typography = theme.typography.clone();
        let dark = theme.appearance.is_dark();
        let keyboard_modality = InputModality::current(cx) == InputModality::Keyboard;
        let focus_ring = |focused: bool, radius: f32| {
            (keyboard_modality && focused).then(|| {
                div()
                    .absolute()
                    .inset(px(-3.0))
                    .rounded(px(radius + 3.0))
                    .border(px(2.0))
                    .border_color(palette.alias_link)
            })
        };
        let width = px(380.0).min((viewport.width - px(32.0)).max(px(0.0)));
        let max_height = (viewport.height - px(32.0)).max(px(0.0));
        let view = self.interaction.view().cloned();
        let details_open = self.interaction.details_open();
        let reduced_motion = self.reduced_motion;

        let mut root = div()
            .id("update-dialog-root")
            .w(viewport.width)
            .h(viewport.height)
            .flex()
            .items_center()
            .justify_center()
            .bg(palette.alias_bg_mask_1)
            .font_family(typography.text_family.clone())
            .text_color(palette.alias_label_primary)
            .opacity(opacity)
            .occlude()
            .tab_group()
            .on_key_down(cx.listener(Self::key_down));

        if let Some(view) = view {
            let busy = view.busy_button.is_some();
            let mut content = div()
                .id("update-dialog-content")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll);

            let close_color = palette.alias_label_primary;
            let close_hover = palette.alias_interactive_bg_hover;
            let mut close = div()
                .id("update-dialog-close")
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(28.0))
                .rounded_full()
                .text_color(close_color)
                .child(
                    svg()
                        .path(UPDATE_CLOSE_ASSET)
                        .size(px(14.0))
                        .text_color(close_color),
                );
            if !busy {
                close = close
                    .track_focus(&self.close_focus)
                    .cursor_pointer()
                    .hover(move |style| style.bg(close_hover))
                    .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                        if event.is_keyboard() {
                            return;
                        }
                        InputModality::set(cx, InputModality::Pointer);
                        if let Some(view) = this.interaction.view() {
                            this.respond(view.cancel_id, cx);
                        }
                    }))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "space" {
                            Self::activation_key(event, window, cx);
                            this.close_space_armed = true;
                        } else if Self::activation_key(event, window, cx)
                            && let Some(view) = this.interaction.view()
                        {
                            this.respond(view.cancel_id, cx);
                        }
                    }))
                    .on_key_up(cx.listener(|this, event: &KeyUpEvent, window, cx| {
                        let armed = event.keystroke.key == "space"
                            && std::mem::take(&mut this.close_space_armed);
                        if Self::activation_key_up(event, window, cx)
                            && armed
                            && let Some(view) = this.interaction.view()
                        {
                            this.respond(view.cancel_id, cx);
                        }
                    }));
            } else {
                close = close.opacity(0.5);
            }
            if let Some(ring) = focus_ring(self.close_focus.is_focused(window), 14.0) {
                close = close.child(ring);
            }

            content = content.child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap(px(8.0))
                    .mb(px(12.0))
                    .child(
                        div()
                            .min_w_0()
                            .min_h(px(28.0))
                            .text_size(px(16.0))
                            .line_height(px(24.0))
                            .font_weight(FontWeight(500.0))
                            .child(view.message.clone()),
                    )
                    .child(close),
            );

            if !view.detail.is_empty() {
                content = content.child(
                    div()
                        .text_size(px(14.0))
                        .line_height(px(22.0))
                        .whitespace_normal()
                        .child(view.detail.clone()),
                );
            }

            if !view.technical_details.is_empty() {
                let summary_color = palette.alias_label_secondary;
                let mut summary = div()
                    .id("update-dialog-technical-summary")
                    .track_focus(&self.summary_focus)
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .mt(px(12.0))
                    .cursor_pointer()
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(summary_color)
                    .child(
                        svg()
                            .path(icon_asset_path("triangle-right-fill", IconWeight::Regular))
                            .size(px(10.0))
                            .text_color(summary_color)
                            .with_transformation(Transformation::rotate(radians(
                                if details_open {
                                    std::f32::consts::TAU / 4.0
                                } else {
                                    0.0
                                },
                            ))),
                    )
                    .child(view.technical_details_label.clone())
                    .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                        if event.is_keyboard() {
                            return;
                        }
                        InputModality::set(cx, InputModality::Pointer);
                        this.toggle_details(cx);
                    }))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "space" {
                            Self::activation_key(event, window, cx);
                            this.summary_space_armed = true;
                        } else if Self::activation_key(event, window, cx) {
                            this.toggle_details(cx);
                        }
                    }))
                    .on_key_up(cx.listener(|this, event: &KeyUpEvent, window, cx| {
                        let armed = event.keystroke.key == "space"
                            && std::mem::take(&mut this.summary_space_armed);
                        if Self::activation_key_up(event, window, cx) && armed {
                            this.toggle_details(cx);
                        }
                    }));
                if let Some(ring) = focus_ring(self.summary_focus.is_focused(window), 0.0) {
                    summary = summary.child(ring);
                }
                if details_open {
                    let technical_max = px(180.0).min(viewport.height * 0.3);
                    content = content.child(summary).child(
                        div()
                            .id("update-dialog-technical-content")
                            .track_focus(&self.technical_focus)
                            .relative()
                            .when(
                                keyboard_modality && self.technical_focus.is_focused(window),
                                |element| {
                                    element.child(
                                        div()
                                            .absolute()
                                            .inset(px(-3.0))
                                            .rounded(px(11.0))
                                            .border(px(2.0))
                                            .border_color(palette.alias_link),
                                    )
                                },
                            )
                            .mt(px(8.0))
                            .p(px(10.0))
                            .max_h(technical_max)
                            .overflow_y_scroll()
                            .track_scroll(&self.technical_scroll)
                            .rounded(px(8.0))
                            .bg(palette.alias_markdown_code_block)
                            .font_family(typography.code_family.clone())
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .whitespace_normal()
                            .child(view.technical_details.clone()),
                    );
                } else {
                    content = content.child(summary);
                }
            }

            let mut actions = div()
                .id("update-dialog-actions")
                .flex()
                .flex_col()
                .gap(px(8.0))
                .mt(px(20.0))
                .bg(palette.alias_bg_layer_1);
            for (index, label) in view.buttons.iter().enumerate() {
                let primary = index == 0;
                let is_busy = view.busy_button == Some(index);
                let fill = if primary {
                    palette.alias_button_primary_fill
                } else {
                    palette.alias_button_primary_dimmed
                };
                let hover = if primary {
                    palette.alias_button_primary_hover
                } else {
                    palette.alias_interactive_bg_hover
                };
                let ink = if primary {
                    palette.alias_label_primary_inverted
                } else {
                    palette.alias_label_primary
                };
                let mut button = div()
                    .id(("update-dialog-action", index))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0))
                    .min_h(px(44.0))
                    .relative()
                    .px(px(16.0))
                    .py(px(9.0))
                    .rounded(px(12.0))
                    .bg(fill)
                    .text_color(ink)
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .font_weight(FontWeight(500.0));
                if !busy {
                    button = button
                        .track_focus(&self.action_focus[index])
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                            if event.is_keyboard() {
                                return;
                            }
                            InputModality::set(cx, InputModality::Pointer);
                            this.respond(index, cx);
                        }))
                        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.key == "space" {
                                Self::activation_key(event, window, cx);
                                if let Some(armed) = this.action_space_armed.get_mut(index) {
                                    *armed = true;
                                }
                            } else if Self::activation_key(event, window, cx) {
                                this.respond(index, cx);
                            }
                        }))
                        .on_key_up(cx.listener(move |this, event: &KeyUpEvent, window, cx| {
                            let armed = event.keystroke.key == "space"
                                && this
                                    .action_space_armed
                                    .get_mut(index)
                                    .is_some_and(|armed| std::mem::take(armed));
                            if Self::activation_key_up(event, window, cx) && armed {
                                this.respond(index, cx);
                            }
                        }));
                } else if !is_busy {
                    button = button.opacity(0.5);
                }
                if let Some(ring) = focus_ring(self.action_focus[index].is_focused(window), 12.0) {
                    button = button.child(ring);
                }
                if is_busy {
                    let spinner = svg()
                        .path(UPDATE_SPINNER_ASSET)
                        .size(px(14.0))
                        .text_color(ink);
                    let spinner = if reduced_motion {
                        spinner.into_any_element()
                    } else {
                        spinner
                            .with_animation(
                                ("update-dialog-spinner", view.revision),
                                Animation::new(Duration::from_millis(800)).repeat(),
                                |spinner, progress| {
                                    spinner.with_transformation(Transformation::rotate(radians(
                                        progress * std::f32::consts::TAU,
                                    )))
                                },
                            )
                            .into_any_element()
                    };
                    button = button.child(spinner);
                }
                button = button.child(label.clone());
                actions = actions.child(button);
            }

            let mut panel = div()
                .id("update-dialog-panel")
                .track_focus(&self.dialog_focus)
                .relative()
                .flex()
                .flex_col()
                .w(width)
                .max_h(max_height)
                .overflow_hidden()
                .pt(px(22.0))
                .px(px(24.0))
                .pb(px(24.0))
                .rounded(px(24.0))
                .bg(palette.alias_bg_layer_1)
                .child(content)
                .child(actions);
            if dark {
                panel = panel.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(24.0))
                        .border(px(1.0))
                        .border_color(palette.alias_border_l2),
                );
            }
            root = root.child(panel);
        }

        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(revision: u64) -> UpdateDialogView {
        UpdateDialogView {
            busy_button: None,
            revision,
            locale: "en".into(),
            title: "Update".into(),
            message: "Install update?".into(),
            detail: "A new version is ready.".into(),
            buttons: vec!["Install".into(), "Later".into()],
            cancel_id: 1,
            close_label: "Close".into(),
            technical_details: "diagnostics".into(),
            technical_details_label: "Technical details".into(),
        }
    }

    #[test]
    fn stale_revisions_are_ignored_and_new_revisions_reset_interaction() {
        let mut interaction = UpdateDialogInteraction::default();
        assert_eq!(
            interaction.apply(Some(view(3))),
            UpdateDialogApplyOutcome::Applied
        );
        interaction.toggle_details();
        assert!(interaction.details_open());
        assert_eq!(
            interaction.apply(Some(view(3))),
            UpdateDialogApplyOutcome::IgnoredStaleRevision
        );
        assert_eq!(
            interaction.apply(Some(view(2))),
            UpdateDialogApplyOutcome::IgnoredStaleRevision
        );
        assert!(interaction.details_open());
        assert_eq!(
            interaction.apply(Some(view(4))),
            UpdateDialogApplyOutcome::Applied
        );
        assert!(!interaction.details_open());
        assert!(!interaction.is_responding());
    }

    #[test]
    fn responses_are_single_flight_busy_aware_and_rearmed_on_failure() {
        let mut interaction = UpdateDialogInteraction::default();
        interaction.apply(Some(view(8)));
        assert_eq!(
            interaction.respond(1),
            Some(UpdateDialogResponse {
                revision: 8,
                index: 1
            })
        );
        assert_eq!(interaction.respond(0), None);
        interaction.response_rejected();
        assert!(!interaction.is_responding());

        let mut busy = view(9);
        busy.busy_button = Some(0);
        interaction.apply(Some(busy));
        assert_eq!(interaction.respond(1), None);
    }

    #[test]
    fn hide_retains_content_for_fade_and_blocks_new_responses() {
        let mut interaction = UpdateDialogInteraction::default();
        interaction.apply(Some(view(2)));
        assert_eq!(interaction.apply(None), UpdateDialogApplyOutcome::Hidden);
        assert!(!interaction.is_visible());
        assert!(interaction.is_responding());
        assert!(interaction.view().is_some());
        assert_eq!(interaction.respond(1), None);
    }
}
