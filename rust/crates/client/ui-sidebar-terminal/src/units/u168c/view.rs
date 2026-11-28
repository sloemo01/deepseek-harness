//! GPUI terminal body, title badges and shell-menu presentation.

use dsh_ui_prelude::gpui::{Context, Render, SharedString, Window, div, prelude::*, px};
use dsh_ui_prelude::locale::Catalog;
use dsh_ui_prelude::{ActiveTheme, Locale, icon};

use super::locales;
use super::model::{
    TerminalIssue, TerminalStatus, TerminalViewState, status_locale_key, terminal_status,
};

fn locale(cx: &dsh_ui_prelude::gpui::App) -> Locale {
    cx.try_global::<Catalog>()
        .map_or(Locale::En, |catalog| catalog.locale())
}

pub fn terminal_copy(
    cx: &dsh_ui_prelude::gpui::App,
    key: &str,
    args: &[(&str, &str)],
) -> SharedString {
    locales::copy(locale(cx), key, args).into()
}

/// Native terminal presentation. Process I/O belongs to the terminal-controller
/// seam; this view faithfully renders every state the sidebar tab exposes.
pub struct TerminalBodyView {
    pub state: TerminalViewState,
    pub visible: bool,
    pub on_connect: Option<fn(&mut Context<Self>)>,
    pub on_reconnect: Option<fn(&mut Context<Self>)>,
    pub on_new: Option<fn(&mut Context<Self>)>,
}

impl TerminalBodyView {
    pub fn new(state: TerminalViewState) -> Self {
        Self {
            state,
            visible: true,
            on_connect: None,
            on_reconnect: None,
            on_new: None,
        }
    }

    fn button(
        id: &'static str,
        label: SharedString,
        primary: bool,
        cx: &mut Context<Self>,
    ) -> dsh_ui_prelude::gpui::Stateful<dsh_ui_prelude::gpui::Div> {
        let p = cx.theme().palette;
        div()
            .id(id)
            .h(px(if primary { 32.0 } else { 24.0 }))
            .px(px(if primary { 14.0 } else { 9.0 }))
            .ml(px(8.0))
            .flex()
            .items_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .bg(if primary {
                p.alias_button_primary_fill
            } else {
                p.alias_button_tool_bar_fill
            })
            .text_color(if primary {
                p.alias_label_on_color
            } else {
                p.alias_label_primary
            })
            .hover(move |style| {
                style.bg(if primary {
                    p.alias_button_primary_hover
                } else {
                    p.alias_button_tool_bar_hover
                })
            })
            .child(label)
    }
}

impl Render for TerminalBodyView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let state = &self.state;
        let missing = state.issue == Some(TerminalIssue::MissingTerminal);
        let mut root = div()
            .flex()
            .flex_col()
            .size_full()
            .bg(p.alias_bg_base)
            .text_color(p.alias_label_primary)
            .font_family(cx.theme().typography.text_family.clone());
        if missing {
            return root.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(px(12.0))
                    .child(icon("api-outline").size(36.0))
                    .child(
                        div()
                            .text_color(p.alias_label_secondary)
                            .child(terminal_copy(cx, "missingTerminal", &[])),
                    )
                    .child(
                        Self::button(
                            "terminal-new-missing",
                            terminal_copy(cx, "new", &[]),
                            true,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(callback) = this.on_new {
                                callback(cx)
                            }
                        })),
                    ),
            );
        }
        let status = terminal_status(state);
        let retry = matches!(
            state.phase,
            super::model::TerminalPhase::Failed | super::model::TerminalPhase::Disconnected
        ) && !matches!(
            status,
            Some(TerminalStatus::Exited(_)) | Some(TerminalStatus::Closed)
        );
        let readonly = state.phase == super::model::TerminalPhase::Connected
            && state.process_state == Some(super::model::TerminalProcessState::Running)
            && !state.writable;
        if status.is_some() || retry || readonly {
            let mut row = div()
                .flex()
                .items_center()
                .min_h(px(28.0))
                .px(px(10.0))
                .text_size(px(12.0))
                .text_color(p.alias_label_secondary);
            if let Some(status) = &status {
                let text = if let TerminalStatus::Exited(code) = status {
                    let code = code.map_or("—".into(), |value| value.to_string());
                    terminal_copy(cx, status_locale_key(status), &[("code", &code)])
                } else {
                    terminal_copy(cx, status_locale_key(status), &[])
                };
                row = row.child(text);
            }
            if readonly {
                row = row.child(terminal_copy(cx, "readonly", &[])).child(
                    Self::button(
                        "terminal-take-control",
                        terminal_copy(cx, "control", &[]),
                        false,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(callback) = this.on_connect {
                            callback(cx)
                        }
                    })),
                );
            }
            if retry {
                row = row.child(
                    Self::button(
                        "terminal-reconnect",
                        terminal_copy(cx, "reconnect", &[]),
                        false,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(callback) = this.on_reconnect {
                            callback(cx)
                        }
                    })),
                );
            }
            if matches!(
                status,
                Some(TerminalStatus::Exited(_)) | Some(TerminalStatus::Closed)
            ) {
                row = row.child(
                    Self::button(
                        "terminal-new-ended",
                        terminal_copy(cx, "new", &[]),
                        false,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(callback) = this.on_new {
                            callback(cx)
                        }
                    })),
                );
            }
            root = root.child(row);
        }
        root = root.child(
            div()
                .flex_1()
                .min_h_0()
                .m(px(4.0))
                .p(px(8.0))
                .rounded(px(4.0))
                .bg(gpui_color(p.alias_bg_layer_1))
                .text_color(p.alias_label_primary)
                .font_family("ui-monospace, SFMono-Regular, Menlo, Consolas, monospace")
                .text_size(px(13.0))
                .line_height(px(18.0))
                .overflow_hidden()
                .child(if state.screen_text.is_empty() {
                    SharedString::from(" ")
                } else {
                    SharedString::from(state.screen_text.clone())
                }),
        );
        let error = state.error.clone().or_else(|| {
            state
                .issue
                .map(|issue| terminal_copy(cx, issue.locale_key(), &[]).to_string())
        });
        if let Some(error) = error {
            root = root.child(
                div()
                    .px(px(10.0))
                    .py(px(5.0))
                    .text_size(px(12.0))
                    .text_color(p.alias_state_error_primary)
                    .child(terminal_copy(cx, "failed", &[("message", &error)])),
            );
        }
        root
    }
}

fn gpui_color(color: dsh_ui_prelude::gpui::Rgba) -> dsh_ui_prelude::gpui::Rgba {
    color
}

/// Title row content: terminal glyph plus Agent/Sandbox badge precedence.
pub fn terminal_title_parts(
    state: &TerminalViewState,
    fallback: &str,
) -> (String, Option<&'static str>) {
    let title = state.title.clone().unwrap_or_else(|| fallback.to_owned());
    let badge = if state.agent_controlled {
        Some("badge.agent")
    } else if state.sandbox_mode.is_some() {
        Some("badge.sandbox")
    } else {
        None
    };
    (title, badge)
}
