//! General Settings row for the composer's busy-state Enter preference.

use std::rc::Rc;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, Context, FocusHandle, Render, Window, div, px};
use dsh_ui_prelude::{ActiveTheme, FocusRing, Localize, icon, locale::ns, metrics::radius};

use crate::units::u117a::input_machine::InputSubmitMode;

/// Registration-side preference writer facade. The settings/service lane owns
/// persistence; this row only needs the two oracle operations.
pub trait EnterBehaviorPreference {
    fn busy_enter(&self) -> InputSubmitMode;
    fn set_busy_enter(&self, behavior: InputSubmitMode);
}

/// Simple in-memory implementation useful for embedding and tests.
#[derive(Clone, Debug, Default)]
pub struct MemoryEnterBehaviorPreference {
    behavior: std::rc::Rc<std::cell::Cell<InputSubmitMode>>,
}

impl EnterBehaviorPreference for MemoryEnterBehaviorPreference {
    fn busy_enter(&self) -> InputSubmitMode {
        self.behavior.get()
    }
    fn set_busy_enter(&self, behavior: InputSubmitMode) {
        self.behavior.set(behavior);
    }
}

/// Native state behind the Enter behavior settings row.
pub struct EnterBehaviorRow {
    behavior: InputSubmitMode,
    set_behavior: Rc<dyn Fn(InputSubmitMode)>,
    open: bool,
    focus: FocusHandle,
}

impl EnterBehaviorRow {
    pub fn new(
        behavior: InputSubmitMode,
        set_behavior: impl Fn(InputSubmitMode) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            behavior,
            set_behavior: Rc::new(set_behavior),
            open: false,
            focus: cx.focus_handle(),
        }
    }

    pub fn from_preference(
        preference: Rc<dyn EnterBehaviorPreference>,
        cx: &mut Context<Self>,
    ) -> Self {
        let behavior = preference.busy_enter();
        Self::new(behavior, move |next| preference.set_busy_enter(next), cx)
    }

    /// Mirror a preference snapshot after the owning service notifies.
    pub fn sync(&mut self, behavior: InputSubmitMode, cx: &mut Context<Self>) {
        if self.behavior != behavior {
            self.behavior = behavior;
            cx.notify();
        }
    }

    pub fn behavior(&self) -> InputSubmitMode {
        self.behavior
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    fn choose(&mut self, behavior: InputSubmitMode, cx: &mut Context<Self>) {
        self.open = false;
        (self.set_behavior)(behavior);
        self.behavior = behavior;
        cx.notify();
    }
}

fn option_key(behavior: InputSubmitMode) -> &'static str {
    match behavior {
        InputSubmitMode::Queue => "settings.enter.queue",
        InputSubmitMode::Steer => "settings.enter.steer",
    }
}

impl Render for EnterBehaviorRow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let palette = cx.theme().palette;
        let active = self.behavior;
        let selected_label = cx.t(ns::CONVERSATION, option_key(active));
        let mut control = div().relative().flex_none().child(
            div()
                .id("enter-behavior-selector")
                .track_focus(&self.focus)
                .focus_ring(cx)
                .flex()
                .items_center()
                .gap(px(12.0))
                .h(px(36.0))
                .px(px(14.0))
                .rounded(px(radius::MD))
                .bg(palette.alias_bg_module_platform)
                .hover(|style| style.bg(palette.alias_interactive_bg_hover))
                .cursor_pointer()
                .text_size(px(14.0))
                .line_height(px(22.0))
                .text_color(palette.alias_label_primary)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open = !this.open;
                    cx.notify();
                }))
                .child(selected_label)
                .child(
                    icon("chevron-down-outline")
                        .size(16.0)
                        .color(palette.alias_label_primary),
                ),
        );
        if self.open {
            control =
                control.child(
                    div()
                        .absolute()
                        .top(px(40.0))
                        .right(px(0.0))
                        .min_w(px(144.0))
                        .p(px(4.0))
                        .rounded(px(radius::LG))
                        .bg(palette.specific_menu)
                        .shadow(cx.theme().elevation_panel(palette.alias_border_l1))
                        .flex()
                        .flex_col()
                        .children(
                            [InputSubmitMode::Queue, InputSubmitMode::Steer]
                                .into_iter()
                                .map(|behavior| {
                                    let selected = behavior == active;
                                    let label = cx.t(ns::CONVERSATION, option_key(behavior));
                                    div()
                                        .id(gpui::SharedString::from(format!(
                                            "enter-behavior-{}",
                                            match behavior {
                                                InputSubmitMode::Queue => "queue",
                                                InputSubmitMode::Steer => "steer",
                                            }
                                        )))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(16.0))
                                        .h(px(34.0))
                                        .px(px(8.0))
                                        .rounded(px(radius::MD))
                                        .cursor_pointer()
                                        .text_size(px(13.0))
                                        .line_height(px(20.0))
                                        .text_color(palette.alias_label_primary)
                                        .hover(|style| style.bg(palette.alias_interactive_bg_hover))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.choose(behavior, cx)
                                        }))
                                        .child(label)
                                        .child(div().w(px(16.0)).when(selected, |check| {
                                            check.child(
                                                icon("check-outline")
                                                    .size(16.0)
                                                    .color(palette.alias_label_secondary),
                                            )
                                        }))
                                }),
                        ),
                );
        }

        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .py(px(16.0))
            .border_b(px(0.5))
            .border_color(palette.alias_border_l2)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .pr(px(48.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .line_height(px(22.0))
                            .text_color(palette.alias_label_primary)
                            .child(cx.t(ns::CONVERSATION, "settings.enter.title")),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .text_color(palette.alias_label_tertiary)
                            .child(cx.t(ns::CONVERSATION, "settings.enter.description")),
                    ),
            )
            .child(control)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_preference_round_trips() {
        let preference = MemoryEnterBehaviorPreference::default();
        assert_eq!(preference.busy_enter(), InputSubmitMode::Queue);
        preference.set_busy_enter(InputSubmitMode::Steer);
        assert_eq!(preference.busy_enter(), InputSubmitMode::Steer);
    }

    #[test]
    fn option_keys_match_oracle_order() {
        assert_eq!(option_key(InputSubmitMode::Queue), "settings.enter.queue");
        assert_eq!(option_key(InputSubmitMode::Steer), "settings.enter.steer");
    }
}
