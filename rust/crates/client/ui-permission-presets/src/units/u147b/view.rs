use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale,
    components::truncated,
    gpui::{
        Context, Div, ElementId, EventEmitter, FocusHandle, FontWeight, IntoElement, KeyDownEvent,
        Render, Stateful, Window, div, prelude::*, px,
    },
    icon,
};

use super::{AUTO_REVIEW, Catalog, Choice, Choices, Gate, Mutation, Preset, copy};

#[derive(Clone, Debug)]
pub enum Surface {
    Session {
        current: String,
        locked: bool,
        compact: bool,
    },
    Settings {
        configured: Option<String>,
        revision: u64,
        writable: bool,
    },
}

#[derive(Clone)]
enum Action {
    Toggle,
    Pick(String),
    Acknowledge,
    Confirm,
    Dismiss,
}

pub struct Picker {
    catalog: Option<Catalog>,
    surface: Surface,
    locale: Locale,
    open: bool,
    highlighted: usize,
    confirmation: Option<(String, Gate, bool)>,
    pending: Option<Mutation>,
    focus: FocusHandle,
}

impl EventEmitter<Mutation> for Picker {}

impl Picker {
    pub fn new(surface: Surface, locale: Locale, cx: &mut Context<Self>) -> Self {
        Self {
            catalog: None,
            surface,
            locale,
            open: false,
            highlighted: 0,
            confirmation: None,
            pending: None,
            focus: cx.focus_handle(),
        }
    }

    pub fn project(
        &mut self,
        catalog: Option<Catalog>,
        surface: Surface,
        locale: Locale,
        cx: &mut Context<Self>,
    ) {
        self.catalog = catalog;
        self.surface = surface;
        self.locale = locale;
        if self.choices().is_none_or(|choices| !choices.writable) {
            self.open = false;
            self.confirmation = None;
        }
        if let Some((id, gate, _)) = &self.confirmation
            && self
                .choices()
                .is_none_or(|choices| choices.choose(id) != Choice::Confirm(*gate))
        {
            self.confirmation = None;
        }
        cx.notify();
    }

    pub fn settle(&mut self, mutation: &Mutation, cx: &mut Context<Self>) {
        if self.pending.as_ref() == Some(mutation) {
            self.pending = None;
            cx.notify();
        }
    }

    fn choices(&self) -> Option<Choices<'_>> {
        let catalog = self.catalog.as_ref()?;
        match &self.surface {
            Surface::Session {
                current, locked, ..
            } => Some(catalog.session(current, *locked)),
            Surface::Settings {
                configured,
                revision,
                writable,
            } => catalog
                .default_choices(configured.as_deref(), *revision, *writable)
                .ok(),
        }
    }

    fn t(&self, key: &str) -> &'static str {
        match self.surface {
            Surface::Session { .. } => copy::access(self.locale, key),
            Surface::Settings { .. } => copy::settings(self.locale, key),
        }
    }

    fn label(&self, preset: &Preset) -> String {
        // Only the session surface owns the Auto review product label; the
        // settings row labels every advertised default through the shared
        // preset display rule.
        if preset.value == AUTO_REVIEW && matches!(self.surface, Surface::Session { .. }) {
            return self.t("auto.label").into();
        }
        preset.label(|key| Some(self.t(key).into()))
    }

    fn perform(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        let mutation = match action {
            Action::Toggle => {
                let Some(choices) = self.choices().filter(|choices| choices.writable) else {
                    return;
                };
                if self.confirmation.is_some() {
                    return;
                }
                self.highlighted = choices
                    .options()
                    .iter()
                    .position(|preset| preset.value == choices.current())
                    .unwrap_or(0);
                self.open = !self.open;
                if self.open {
                    window.focus(&self.focus);
                }
                None
            }
            Action::Pick(id) => {
                if self.confirmation.is_some() {
                    return;
                }
                self.open = false;
                let Some(choices) = self.choices() else {
                    return;
                };
                match choices.choose(&id) {
                    Choice::Confirm(gate) => {
                        self.confirmation = Some((id, gate, false));
                        window.focus(&self.focus);
                        None
                    }
                    _ => choices.mutation(&id, None),
                }
            }
            Action::Acknowledge => {
                if let Some((_, _, checked)) = &mut self.confirmation {
                    *checked = !*checked;
                }
                None
            }
            Action::Confirm => {
                let Some((id, gate, true)) = &self.confirmation else {
                    return;
                };
                let mutation = self
                    .choices()
                    .and_then(|choices| choices.mutation(id, Some(*gate)));
                self.confirmation = None;
                mutation
            }
            Action::Dismiss => {
                self.open = false;
                self.confirmation = None;
                window.focus(&self.focus);
                None
            }
        };
        if let Some(mutation) = mutation {
            self.pending = Some(mutation.clone());
            cx.emit(mutation);
        }
        cx.notify();
    }

    fn control(
        &self,
        body: Div,
        id: impl Into<ElementId>,
        action: Action,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = cx.theme().palette;
        let control = body.id(id);
        if disabled {
            return control.text_color(p.alias_label_dimmed);
        }
        let click = action.clone();
        control
            .focusable()
            .tab_index(0)
            .cursor_pointer()
            .focus_ring_inset(cx)
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .active(move |style| style.bg(p.alias_interactive_bg_active))
            .on_click(
                cx.listener(move |this, _, window, cx| this.perform(click.clone(), window, cx)),
            )
            .on_key_down(cx.listener(move |this, key: &KeyDownEvent, window, cx| {
                if !key.is_held && matches!(key.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    this.perform(action.clone(), window, cx);
                }
            }))
    }
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let shadow = theme.elevation_panel(p.alias_border_l1);
        let Some(choices) = self.choices() else {
            if !matches!(self.surface, Surface::Settings { .. }) {
                return div();
            }
            // The settings row keeps its title and description chrome while the
            // catalog is loading or the default is not advertised; only the
            // control fallback carries the state copy.
            let fallback = self.t(if self.catalog.is_none() {
                "loading"
            } else {
                "unavailable"
            });
            return div()
                .flex()
                .justify_between()
                .items_center()
                .gap(px(8.))
                .py(px(16.))
                .border_b(px(0.5))
                .border_color(p.alias_border_l2)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .pr(px(48.))
                        .child(
                            truncated(self.t("title"))
                                .text_size(px(14.))
                                .line_height(px(22.))
                                .text_color(p.alias_label_primary),
                        )
                        .child(
                            truncated(self.t("description"))
                                .text_color(p.alias_label_tertiary)
                                .text_size(px(12.))
                                .line_height(px(18.)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .h(px(36.))
                        .items_center()
                        .gap(px(12.))
                        .px(px(14.))
                        .rounded(px(12.))
                        .bg(p.alias_bg_module_platform)
                        .text_size(px(14.))
                        .line_height(px(22.))
                        .text_color(p.alias_label_dimmed)
                        .child(fallback)
                        .child(icon("chevron-down-outline").size(14.)),
                );
        };
        let selected = self
            .pending
            .as_ref()
            .map_or(choices.current(), |pending| pending.preset.as_str());
        let options = choices.options();
        let initial = Preset {
            value: selected.into(),
            name: selected.into(),
            description: None,
        };
        let current = options
            .iter()
            .find(|preset| preset.value == selected)
            .unwrap_or(&initial);
        let builtin = matches!(
            current.value.as_str(),
            "read-only" | "workspace-write" | super::FULL_ACCESS | AUTO_REVIEW
        );
        let compact = matches!(self.surface, Surface::Session { compact: true, .. });
        let chevron = icon(if self.open {
            "chevron-up-outline"
        } else {
            "chevron-down-outline"
        })
        .size(14.);
        let trigger = if matches!(self.surface, Surface::Settings { .. }) {
            // Settings `.selector` pill: taller module-platform control with
            // symmetric padding and no permission glyph.
            div()
                .flex()
                .h(px(36.))
                .min_w_0()
                .items_center()
                .gap(px(12.))
                .px(px(14.))
                .rounded(px(12.))
                .bg(p.alias_bg_module_platform)
                .text_size(px(14.))
                .line_height(px(22.))
                .text_color(p.alias_label_primary)
                .child(truncated(self.label(current)))
                .child(chevron)
        } else {
            div()
                .flex()
                .h(px(28.))
                .max_w(px(220.))
                .min_w_0()
                .items_center()
                .gap(px(4.))
                .pl(px(12.))
                .pr(px(4.))
                .rounded(px(8.))
                .text_size(px(13.))
                .line_height(px(20.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.alias_label_secondary)
                .when(builtin, |row| row.child(icon("shield-outline").size(16.)))
                .when(!builtin || !compact, |row| {
                    row.child(truncated(self.label(current)))
                })
                .child(div().text_color(p.alias_label_caption).child(chevron))
        };
        let mut shell = div()
            .id("permission-picker")
            .relative()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, key: &KeyDownEvent, window, cx| {
                if !this.open && this.confirmation.is_none() {
                    return;
                }
                let count = this.choices().map_or(0, |choices| choices.options().len());
                match key.keystroke.key.as_str() {
                    "escape" => this.perform(Action::Dismiss, window, cx),
                    "up" if this.open && count > 0 => {
                        this.highlighted = (this.highlighted + count - 1) % count
                    }
                    "down" if this.open && count > 0 => {
                        this.highlighted = (this.highlighted + 1) % count
                    }
                    "enter" if this.open && !key.is_held => {
                        if let Some(id) = this
                            .choices()
                            .and_then(|choices| choices.options().get(this.highlighted))
                            .map(|preset| preset.value.clone())
                        {
                            this.perform(Action::Pick(id), window, cx);
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .child(self.control(
                trigger,
                "permission-trigger",
                Action::Toggle,
                !choices.writable
                    || self.pending.is_some()
                    || self.confirmation.is_some()
                    || (matches!(self.surface, Surface::Settings { .. }) && options.is_empty()),
                cx,
            ));
        if self.open {
            // The session picker opens upward from the composer; the settings
            // row menu drops downward end-aligned like the shared Menu.
            let settings_surface = matches!(self.surface, Surface::Settings { .. });
            let panel = div()
                .absolute()
                .when(!settings_surface, |panel| panel.bottom_full())
                .when(settings_surface, |panel| panel.top_full().right_0())
                .when(!settings_surface, |panel| panel.left_0())
                .w(px(260.))
                .p(px(4.))
                .rounded(px(12.))
                .bg(p.specific_menu)
                .shadow(shadow.clone())
                .children(options.iter().enumerate().map(|(index, preset)| {
                    // Badge and detail copy belong to the session surface; the
                    // settings menu rows carry only label and selection mark.
                    let session_surface = matches!(self.surface, Surface::Session { .. });
                    let description = if !session_surface {
                        None
                    } else if preset.value == AUTO_REVIEW {
                        Some(self.t("auto.description"))
                    } else {
                        preset.description.as_deref()
                    };
                    let row = div()
                        .flex()
                        .gap(px(8.))
                        .items_center()
                        .rounded(px(8.))
                        .px(px(8.))
                        .py(px(5.))
                        .text_color(p.alias_label_primary)
                        .when(index == self.highlighted, |row| {
                            row.bg(p.alias_interactive_bg_hover)
                        })
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(4.))
                                        .items_center()
                                        .child(truncated(self.label(preset)).text_size(px(13.)))
                                        .when(
                                            preset.value == AUTO_REVIEW && session_surface,
                                            |row| {
                                                row.child(
                                                    div()
                                                        .flex_none()
                                                        .text_size(px(8.))
                                                        .line_height(px(10.))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(p.alias_label_tertiary)
                                                        .child(self.t("auto.badge")),
                                                )
                                            },
                                        ),
                                )
                                .children(description.map(|description| {
                                    div()
                                        .text_size(px(12.))
                                        .text_color(p.alias_label_tertiary)
                                        .child(description.to_owned())
                                })),
                        )
                        .when(preset.value == selected, |row| {
                            row.child(icon("check-outline").size(14.))
                        });
                    self.control(
                        row,
                        ("permission-option", index),
                        Action::Pick(preset.value.clone()),
                        false,
                        cx,
                    )
                }));
            shell = shell.child(panel);
        }
        if let Some((_, gate, checked)) = self.confirmation {
            let prefix = gate.translation_prefix();
            let panel = div()
                .absolute()
                .bottom_full()
                .left_0()
                .w(px(350.))
                .p(px(16.))
                .rounded(px(12.))
                .bg(p.alias_bg_base)
                .shadow(shadow)
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(self.t(&format!("{prefix}.title"))),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .child(self.t(&format!("{prefix}.description"))),
                )
                .child(
                    self.control(
                        div()
                            .flex()
                            .gap(px(8.))
                            .items_center()
                            .text_size(px(13.))
                            .child(
                                div()
                                    .size(px(16.))
                                    .flex_none()
                                    .border_1()
                                    .border_color(p.alias_border_l3)
                                    .rounded(px(4.))
                                    .when(checked, |box_| {
                                        box_.child(icon("check-outline").size(14.))
                                    }),
                            )
                            .child(self.t(&format!("{prefix}.acknowledge"))),
                        "permission-acknowledge",
                        Action::Acknowledge,
                        false,
                        cx,
                    ),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            self.control(
                                div()
                                    .px(px(8.))
                                    .py(px(4.))
                                    .rounded(px(8.))
                                    .child(self.t("confirm.cancel")),
                                "permission-cancel",
                                Action::Dismiss,
                                false,
                                cx,
                            ),
                        )
                        .child(
                            self.control(
                                div()
                                    .px(px(8.))
                                    .py(px(4.))
                                    .rounded(px(8.))
                                    .child(self.t(&format!("{prefix}.enable"))),
                                "permission-enable",
                                Action::Confirm,
                                !checked,
                                cx,
                            ),
                        ),
                );
            shell = shell.child(panel);
        }
        let row = div().child(shell);
        if matches!(self.surface, Surface::Settings { .. }) {
            div()
                .flex()
                .justify_between()
                .items_center()
                .gap(px(8.))
                .py(px(16.))
                .border_b(px(0.5))
                .border_color(p.alias_border_l2)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .pr(px(48.))
                        .child(
                            truncated(self.t("title"))
                                .text_size(px(14.))
                                .line_height(px(22.))
                                .text_color(p.alias_label_primary),
                        )
                        .child(
                            truncated(self.t("description"))
                                .text_color(p.alias_label_tertiary)
                                .text_size(px(12.))
                                .line_height(px(18.)),
                        ),
                )
                .child(row)
        } else {
            row
        }
    }
}
