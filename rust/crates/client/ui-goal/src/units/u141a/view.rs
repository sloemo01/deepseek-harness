use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale,
    components::truncated,
    composer::{ComposerInput, ComposerInputEvent, Draft},
    gpui::{
        App, Context, Div, Entity, EventEmitter, Focusable, FontWeight, IntoElement, Render,
        SharedString, Stateful, Subscription, Window, div, prelude::*, px,
    },
    icon,
};

use super::{
    Activation, ActivationSnapshot, Command, Goal, GoalRef, Phase, Strip, Verb, copy::message,
};

struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded_md()
            .max_w(px(360.))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .text_size(px(12.))
            .child(self.0.clone())
    }
}

#[derive(Clone, Copy)]
enum Gesture {
    Edit,
    Save,
    Cancel,
    Clear,
    Toggle,
}

/// Native GPUI GoalBar. Commands are emitted to the Session owner, which owns
/// the Remote call and later settles the exact command back into this entity.
pub struct GoalStrip {
    strip: Strip,
    goal: Option<Goal>,
    activation: ActivationSnapshot,
    locale: Locale,
    editor: Option<(Entity<ComposerInput>, Subscription)>,
}

impl EventEmitter<Command> for GoalStrip {}

impl GoalStrip {
    pub fn new(locale: Locale) -> Self {
        Self {
            strip: Strip::new(),
            goal: None,
            activation: ActivationSnapshot::default(),
            locale,
            editor: None,
        }
    }

    pub fn project(
        &mut self,
        goal: Option<Goal>,
        activation: ActivationSnapshot,
        locale: Locale,
        cx: &mut Context<Self>,
    ) {
        self.strip.sync(goal.as_ref());
        if self.strip.draft.is_none() {
            self.editor = None;
        }
        self.goal = goal;
        self.activation = activation;
        self.locale = locale;
        cx.notify();
    }

    pub fn settle(
        &mut self,
        command: Command,
        outcome: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        self.strip.settle(command, outcome);
        if self.strip.draft.is_none() {
            self.editor = None;
        }
        cx.notify();
    }

    fn goal_reference(goal: &Goal) -> GoalRef {
        GoalRef {
            id: goal.id.clone(),
            revision: goal.revision,
        }
    }

    fn activation_for(&self, goal: &Goal) -> Option<Activation> {
        self.activation.activation_for(&Self::goal_reference(goal))
    }

    fn perform(&mut self, gesture: Gesture, window: &mut Window, cx: &mut Context<Self>) {
        let Some(goal) = self.goal.as_ref() else {
            return;
        };
        if self.strip.pending() && !matches!(gesture, Gesture::Cancel) {
            return;
        }
        let command =
            match gesture {
                Gesture::Edit => {
                    if self.strip.begin_edit(goal) {
                        let draft = Draft::new(&goal.objective);
                        let label = message(self.locale, "objective.aria");
                        let input = cx.new(|cx| ComposerInput::new(draft, label, cx));
                        let sub =
                            cx.subscribe_in(&input, window, |this, input, event, window, cx| {
                                match event {
                                    ComposerInputEvent::DraftChanged => {
                                        this.strip.draft =
                                            Some(input.read(cx).draft().text().to_owned());
                                        cx.notify();
                                    }
                                    ComposerInputEvent::Submit { modified } => {
                                        if !modified {
                                            this.perform(Gesture::Save, window, cx)
                                        }
                                    }
                                }
                            });
                        window.focus(&input.read(cx).focus_handle(cx));
                        self.editor = Some((input, sub));
                    }
                    None
                }
                Gesture::Save => self.strip.submit_edit(goal),
                Gesture::Cancel => {
                    self.strip.cancel_edit();
                    self.editor = None;
                    None
                }
                Gesture::Clear => self.strip.begin(goal, Verb::Clear),
                Gesture::Toggle => Strip::toggle(goal, self.activation_for(goal))
                    .and_then(|verb| self.strip.begin(goal, verb)),
            };
        if let Some(command) = command {
            cx.emit(command);
        }
        cx.notify();
    }

    fn button(
        &self,
        key: &'static str,
        glyph: &'static str,
        gesture: Gesture,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = cx.theme().palette;
        let label = message(self.locale, key);
        let button = div()
            .id(key)
            .size(px(28.))
            .rounded_full()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .text_color(p.alias_label_tertiary)
            .tooltip(move |_, cx: &mut App| cx.new(|_| Tooltip(label.into())).into())
            .child(icon(glyph).size(14.));
        if disabled {
            return button.opacity(0.4);
        }
        button
            .focusable()
            .tab_index(0)
            .focus_ring_inset(cx)
            .cursor_pointer()
            .hover(move |style| {
                style
                    .bg(p.alias_interactive_bg_hover)
                    .text_color(p.alias_label_secondary)
            })
            .on_click(cx.listener(move |this, _, window, cx| this.perform(gesture, window, cx)))
            .on_key_down(cx.listener(
                move |this, event: &dsh_ui_prelude::gpui::KeyDownEvent, window, cx| {
                    if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        this.perform(gesture, window, cx);
                        cx.stop_propagation();
                    }
                },
            ))
    }
}

impl Render for GoalStrip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(goal) = self.goal.as_ref().filter(|goal| self.strip.visible(goal)) else {
            return div();
        };
        let theme = cx.theme();
        let p = theme.palette;
        let pending = self.strip.pending();
        let bar = div()
            .id("goal-strip")
            .flex()
            .w_full()
            .min_h(px(36.))
            .gap(px(10.))
            .pl(px(12.))
            .pr(px(5.))
            .py(px(4.))
            .rounded(px(12.))
            .bg(p.specific_menu)
            .shadow(theme.elevation_panel(p.alias_border_l1));
        let actions = div().flex().items_center().gap(px(8.)).flex_none();
        let error = self.strip.error.clone().map(|error| {
            truncated(error)
                .flex_1()
                .min_w_0()
                .text_size(px(12.))
                .line_height(px(20.))
                .text_color(p.alias_state_error_primary)
        });
        if let Some((input, _)) = &self.editor {
            let editor_focused = input.read(cx).focus_handle(cx).is_focused(window);
            let empty = self
                .strip
                .draft
                .as_deref()
                .is_none_or(|draft| draft.trim().is_empty());
            return div().w_full().px(px(32.)).flex().justify_center().child(
                bar.max_w(px(880.))
                    .items_end()
                    .on_key_down(cx.listener(
                        |this, event: &dsh_ui_prelude::gpui::KeyDownEvent, window, cx| {
                            if event.keystroke.key == "escape" {
                                this.perform(Gesture::Cancel, window, cx);
                                cx.stop_propagation();
                            }
                        },
                    ))
                    .child(
                        div()
                            .id("goal-editor-scroll")
                            .min_w_0()
                            .flex_1()
                            .min_h(px(28.))
                            .max_h(px(127.))
                            .overflow_y_scroll()
                            .px(px(8.))
                            .py(px(3.))
                            .border(px(0.5))
                            .border_color(if editor_focused {
                                p.alias_state_business_primary
                            } else {
                                p.alias_border_l4
                            })
                            .rounded(px(8.))
                            .bg(p.alias_bg_base)
                            .opacity(if pending { 0.4 } else { 1. })
                            .child(input.clone()),
                    )
                    .children(error)
                    .child(
                        actions
                            .child(self.button(
                                "action.save",
                                "check-outline",
                                Gesture::Save,
                                pending || empty,
                                cx,
                            ))
                            .child(self.button(
                                "action.cancel",
                                "close-outline",
                                Gesture::Cancel,
                                pending,
                                cx,
                            )),
                    ),
            );
        }
        let activation = self.activation_for(goal);
        let label = match (goal.phase, activation) {
            (Phase::Active, Some(Activation::Disarmed)) => "phase.active.disarmed",
            (Phase::Active, _) => "phase.active",
            (Phase::Paused, _) => "phase.paused",
            (Phase::Blocked, _) => "phase.blocked",
            (Phase::Complete, _) => return div(),
        };
        let toggle = Strip::toggle(goal, activation);
        let (key, glyph) = if toggle == Some(Verb::Resume) {
            ("action.resume", "play-outline")
        } else {
            ("action.pause", "pause-outline")
        };
        let bar = if let Some(reason) = goal
            .blocked_reason
            .clone()
            .filter(|_| goal.phase == Phase::Blocked)
        {
            let reason: SharedString = reason.message.into();
            bar.tooltip(move |_, cx| cx.new(|_| Tooltip(reason.clone())).into())
        } else {
            bar
        };
        div().w_full().px(px(32.)).flex().justify_center().child(
            bar.max_w(px(880.))
                .h(px(36.))
                .items_center()
                .child(
                    div()
                        .flex_none()
                        .text_color(p.alias_label_tertiary)
                        .child(icon("goal-outline").size(14.)),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(13.))
                        .line_height(px(24.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.alias_label_primary)
                        .child(message(self.locale, label)),
                )
                .child(
                    truncated(goal.objective.clone())
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .text_color(p.alias_label_primary_dimmed),
                )
                .children(error)
                .child(
                    actions
                        .child(self.button(
                            "action.edit",
                            "edit-outline",
                            Gesture::Edit,
                            pending,
                            cx,
                        ))
                        .child(self.button(
                            "action.clear",
                            "trash-outline",
                            Gesture::Clear,
                            pending,
                            cx,
                        ))
                        .child(self.button(
                            key,
                            glyph,
                            Gesture::Toggle,
                            pending || toggle.is_none(),
                            cx,
                        )),
                ),
        )
    }
}
