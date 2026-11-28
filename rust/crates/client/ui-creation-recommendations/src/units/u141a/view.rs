use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale,
    composer::{ComposerInput, ComposerInputEvent, Draft},
    gpui::{
        App, Context, Div, Entity, EventEmitter, Focusable, FontWeight, IntoElement, KeyDownEvent,
        Render, Stateful, Subscription, Window, div, prelude::*, px,
    },
    icon,
};

use super::{
    CUSTOM_MAX_UTF16, Command, Form, Location, Phase, Projection, Slot, Verb, copy::message,
};

pub struct CreatorDetails {
    pub title: String,
    pub brief: String,
    pub initial_content: Option<String>,
    pub source_retained: bool,
    pub application_status: Option<&'static str>,
}

pub struct Preference;

pub struct CreatorCard {
    details: CreatorDetails,
    form: Form,
    phase: Option<Phase>,
    proposed_slot: Slot,
    applied_slot: Option<Slot>,
    applied_custom: Option<String>,
    dismissed: bool,
    locale: Locale,
    expanded: bool,
    locations_open: bool,
    editor: Option<(Entity<ComposerInput>, Subscription)>,
}

impl EventEmitter<Preference> for CreatorCard {}
impl EventEmitter<Command> for CreatorCard {}

fn limit_custom(text: &str) -> &str {
    let mut len = 0;
    for (index, ch) in text.char_indices() {
        len += ch.len_utf16();
        if len > CUSTOM_MAX_UTF16 {
            return &text[..index];
        }
    }
    text
}

impl CreatorCard {
    pub fn new(
        details: CreatorDetails,
        proposed_slot: Slot,
        locale: Locale,
        dismissed: bool,
    ) -> Self {
        Self {
            details,
            form: Form::default(),
            phase: None,
            proposed_slot,
            applied_slot: None,
            applied_custom: None,
            dismissed,
            locale,
            expanded: false,
            locations_open: false,
            editor: None,
        }
    }

    pub fn project(
        &mut self,
        projection: Projection<'_>,
        locale: Locale,
        dismissed: bool,
        cx: &mut Context<Self>,
    ) {
        self.phase = projection.phase;
        self.applied_slot = projection.applied_slot;
        self.applied_custom = projection.applied_custom.map(str::to_owned);
        self.proposed_slot = projection.proposed_slot;
        self.locale = locale;
        self.dismissed = dismissed;
        if !projection.offer() {
            self.locations_open = false;
            self.editor = None;
        }
        cx.notify();
    }

    pub fn settle(&mut self, command: Command, error_key: Option<String>, cx: &mut Context<Self>) {
        if self.form.settle(command, error_key) {
            cx.notify();
        }
    }

    fn choose(&mut self, location: Location, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.pending().is_some() {
            return;
        }
        self.form.select(location);
        self.locations_open = false;
        if location == Location::Custom {
            self.ensure_editor(window, cx);
            if let Some((editor, _)) = &self.editor {
                window.focus(&editor.read(cx).focus_handle(cx));
            }
        }
        cx.notify();
    }

    fn ensure_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_some() {
            return;
        }
        let text = self
            .form
            .custom
            .as_deref()
            .or(self.applied_custom.as_deref())
            .unwrap_or_default();
        let draft = Draft::new(limit_custom(text));
        let label = message(self.locale, "customPlaceholder");
        let editor = cx.new(|cx| ComposerInput::new(draft, label, cx));
        let subscription = cx.subscribe_in(&editor, window, |this, editor, event, _, cx| {
            if matches!(event, ComposerInputEvent::DraftChanged) {
                let text = editor.read(cx).draft().text();
                let bounded = limit_custom(text).to_owned();
                if text != bounded {
                    editor.update(cx, |editor, cx| editor.set_draft(Draft::new(&bounded), cx));
                }
                this.form.set_custom(bounded);
                cx.notify();
            }
        });
        self.editor = Some((editor, subscription));
    }

    fn run(&mut self, verb: Verb, cx: &mut Context<Self>) {
        let projection = Projection {
            phase: self.phase,
            proposed_slot: self.proposed_slot,
            applied_slot: self.applied_slot,
            applied_custom: self.applied_custom.as_deref(),
        };
        let before = self.dismissed;
        if let Some(command) = self.form.begin(&projection, verb, &mut self.dismissed) {
            self.locations_open = false;
            if !before && self.dismissed {
                cx.emit(Preference);
            }
            cx.emit(command);
            cx.notify();
        }
    }

    fn action(
        &self,
        verb: Verb,
        key: &'static str,
        primary: bool,
        disabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        button(verb.wire(), primary, disabled, cx)
            .child(message(self.locale, key))
            .when(!disabled, |button| {
                button.on_click(cx.listener(move |this, _, _, cx| this.run(verb, cx)))
            })
    }
}

fn phase_key(phase: Phase) -> &'static str {
    match phase {
        Phase::Dismissed => "dismissed",
        Phase::Creating => "creating",
        Phase::Installing => "installing",
        Phase::Cancelled => "cancelled",
        Phase::Installed => "installed",
        Phase::Kept => "kept",
        Phase::Removed => "removed",
        Phase::Failed => "failed",
        Phase::Interrupted => "interrupted",
        Phase::Unconfirmed => "unconfirmed",
    }
}

fn location_key(location: Location) -> &'static str {
    match location {
        Location::Slot(slot) => slot.wire(),
        Location::Custom => "custom",
    }
}

fn button(id: &'static str, primary: bool, disabled: bool, cx: &App) -> Stateful<Div> {
    let p = cx.theme().palette;
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .min_h(px(28.))
        .px(px(8.))
        .rounded(px(8.))
        .text_size(px(13.))
        .when(primary, |button| {
            button
                .bg(p.alias_button_primary_fill)
                .text_color(p.alias_label_on_color)
        })
        .when(disabled, |button| button.opacity(0.45))
        .when(!disabled, |button| {
            button
                .focusable()
                .tab_index(0)
                .focus_ring_inset(cx)
                .cursor_pointer()
                .hover(move |row| {
                    if primary {
                        row.opacity(0.85)
                    } else {
                        row.bg(p.alias_interactive_bg_hover)
                    }
                })
                .active(move |row| {
                    if primary {
                        row.opacity(0.75)
                    } else {
                        row.bg(p.alias_interactive_bg_active)
                    }
                })
        })
}

impl Render for CreatorCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let projection = Projection {
            phase: self.phase,
            proposed_slot: self.proposed_slot,
            applied_slot: self.applied_slot,
            applied_custom: self.applied_custom.as_deref(),
        };
        let p = cx.theme().palette;
        let location = self.form.location(&projection);
        let offer = projection.offer();
        let info = self.form.info_open(&projection, self.dismissed);
        let pending = self.form.pending();
        let busy = pending.is_some();
        if offer && location == Location::Custom {
            self.ensure_editor(window, cx);
        }
        let text = |key: &str| message(self.locale, key);
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .px(px(20.))
            .pt(px(12.))
            .text_size(px(12.))
            .text_color(p.alias_label_secondary)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(text("heading"))
                    .child(
                        button("creator-info", false, false, cx)
                            .w(px(28.))
                            .child(icon("info-outline").size(14.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let projection = Projection {
                                    phase: this.phase,
                                    proposed_slot: this.proposed_slot,
                                    applied_slot: this.applied_slot,
                                    applied_custom: this.applied_custom.as_deref(),
                                };
                                let before = this.dismissed;
                                this.form.toggle_info(&projection, &mut this.dismissed);
                                if !before && this.dismissed {
                                    cx.emit(Preference);
                                }
                                cx.notify();
                            })),
                    ),
            )
            .children(self.phase.map(|phase| {
                div()
                    .text_color(p.alias_label_primary)
                    .child(text(phase_key(phase)))
            }));
        let location_name = text(location_key(location));
        let mut body = div()
            .px(px(20.))
            .pt(px(12.))
            .pb(px(20.))
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(self.details.title.clone()),
            )
            .child(
                div()
                    .mt(px(8.))
                    .text_size(px(13.))
                    .line_height(px(22.1))
                    .text_color(p.alias_label_secondary)
                    .child(self.details.brief.clone()),
            );
        if let Some(initial) = &self.details.initial_content {
            let long = initial.chars().nth(260).is_some();
            let shown = if long && !self.expanded {
                initial.chars().take(260).chain(['…']).collect()
            } else {
                initial.clone()
            };
            body = body.child(
                div()
                    .mt(px(12.))
                    .text_size(px(12.))
                    .text_color(p.alias_label_secondary)
                    .child(div().child(text("initialContent")))
                    .child(div().mt(px(4.)).text_size(px(13.)).child(shown))
                    .when(long, |section| {
                        section.child(
                            button("creator-initial-expand", false, false, cx)
                                .child(text(if self.expanded {
                                    "collapseContent"
                                } else {
                                    "expandContent"
                                }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.expanded = !this.expanded;
                                    cx.notify();
                                })),
                        )
                    }),
            );
        }
        for status in [self.details.application_status, self.form.error()]
            .into_iter()
            .flatten()
        {
            let label = text(status);
            body = body.child(
                div()
                    .mt(px(12.))
                    .text_size(px(12.))
                    .text_color(p.alias_label_secondary)
                    .child(if label.is_empty() {
                        text("unknown")
                    } else {
                        label
                    }),
            );
        }
        let divider = div()
            .mt(px(16.))
            .pt(px(12.))
            .border_t(px(0.5))
            .border_color(p.alias_border_l1);
        if offer {
            let options = [
                Location::Slot(Slot::RightSidebar),
                Location::Slot(Slot::Page),
                Location::Slot(Slot::LeftSidebar),
                Location::Custom,
            ];
            let blocked = busy
                || (location == Location::Custom
                    && self
                        .form
                        .custom
                        .as_deref()
                        .or(self.applied_custom.as_deref())
                        .is_none_or(|value| value.trim().is_empty()));
            body = body.child(
                divider
                    .pt(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().text_size(px(12.)).child(text("location")))
                            .child(
                                button("creator-location", false, busy, cx)
                                    .border(px(0.5))
                                    .border_color(p.alias_border_l2)
                                    .child(location_name)
                                    .child(icon("chevron-down-outline").size(14.))
                                    .when(!busy, |button| {
                                        button.on_click(cx.listener(|this, _, _, cx| {
                                            this.locations_open = !this.locations_open;
                                            cx.notify();
                                        }))
                                    }),
                            ),
                    )
                    .when(self.locations_open && !busy, |controls| {
                        controls.child(
                            div()
                                .id("creator-location-menu")
                                .w(px(264.))
                                .max_w_full()
                                .p(px(4.))
                                .rounded(px(8.))
                                .bg(p.alias_bg_layer_2)
                                .on_key_down(cx.listener(|this, key: &KeyDownEvent, _, cx| {
                                    if key.keystroke.key == "escape" {
                                        this.locations_open = false;
                                        cx.notify();
                                        cx.stop_propagation();
                                    }
                                }))
                                .children(options.into_iter().map(|option| {
                                    let key = location_key(option);
                                    button(key, false, false, cx)
                                        .w_full()
                                        .justify_start()
                                        .child(
                                            div().p(px(4.)).child(div().child(text(key))).child(
                                                div()
                                                    .text_size(px(12.))
                                                    .text_color(p.alias_label_secondary)
                                                    .child(text(&format!("{key}Hint"))),
                                            ),
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.choose(option, window, cx)
                                        }))
                                })),
                        )
                    })
                    .when(location == Location::Custom, |controls| {
                        controls.child(
                            div().text_size(px(12.)).child(text("customLabel")).child(
                                div()
                                    .min_h(px(72.))
                                    .px(px(10.))
                                    .py(px(8.))
                                    .border(px(0.5))
                                    .border_color(p.alias_border_l4)
                                    .rounded(px(8.))
                                    .bg(p.alias_bg_layer_1)
                                    .children(
                                        self.editor
                                            .as_ref()
                                            .filter(|_| !busy)
                                            .map(|(editor, _)| editor.clone()),
                                    )
                                    .when(busy, |field| {
                                        field.opacity(0.45).children(
                                            self.form
                                                .custom
                                                .clone()
                                                .or(self.applied_custom.clone()),
                                        )
                                    }),
                            ),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(self.action(Verb::Dismiss, "dismiss", false, busy, cx))
                            .child(self.action(
                                Verb::Create,
                                if pending == Some(Verb::Create) {
                                    "starting"
                                } else if self.phase.is_some() {
                                    "retry"
                                } else {
                                    "create"
                                },
                                true,
                                blocked,
                                cx,
                            )),
                    ),
            );
        } else {
            let action = match self.phase {
                Some(Phase::Creating) => Some((
                    Verb::Cancel,
                    if busy { "cancelling" } else { "cancel" },
                    false,
                )),
                Some(Phase::Installed | Phase::Kept) => Some((Verb::Undo, "undo", false)),
                Some(Phase::Removed) => Some((
                    Verb::Restore,
                    if busy { "restoring" } else { "restore" },
                    true,
                )),
                _ => None,
            };
            body =
                body.child(
                    divider
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            div()
                                .min_w_0()
                                .text_size(px(12.))
                                .text_color(p.alias_label_secondary)
                                .child(format!(
                                    "{} · {}",
                                    text("location"),
                                    self.applied_custom.as_deref().unwrap_or(location_name)
                                )),
                        )
                        .children(action.map(|(verb, label, primary)| {
                            self.action(verb, label, primary, busy, cx)
                        })),
                );
        }
        div()
            .child(header)
            .when(info, |root| {
                root.child(
                    div()
                        .mx(px(20.))
                        .mt(px(12.))
                        .p(px(12.))
                        .rounded(px(8.))
                        .bg(p.alias_bg_module_platform)
                        .text_size(px(13.))
                        .line_height(px(22.1))
                        .children(
                            [
                                "creationMethod",
                                "creationCost",
                                "creationBackground",
                                "sourceRetained",
                            ]
                            .into_iter()
                            .filter(|key| *key != "sourceRetained" || self.details.source_retained)
                            .map(|key| {
                                div()
                                    .when(key == "creationCost", |row| {
                                        row.font_weight(FontWeight::MEDIUM)
                                    })
                                    .child(text(key))
                            }),
                        ),
                )
            })
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_text_limit_does_not_split_utf16_surrogate_pairs() {
        let prefix = "a".repeat(CUSTOM_MAX_UTF16 - 1);
        assert_eq!(limit_custom(&format!("{prefix}🐋")), prefix);
        let exact = format!("{}🐋", "a".repeat(CUSTOM_MAX_UTF16 - 2));
        assert_eq!(limit_custom(&exact), exact);
    }
}
