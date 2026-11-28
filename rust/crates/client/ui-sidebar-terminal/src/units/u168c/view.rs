//! GPUI terminal body, title badges and shell-menu presentation.

use dsh_api_terminal_controller::units::u004b::types::{
    TerminalCellColor, TerminalRow, TerminalStyledScreen,
};
use dsh_ui_prelude::gpui::{
    Context, FontStyle, FontWeight, HighlightStyle, Render, Rgba, SharedString, StyledText,
    UnderlineStyle, Window, div, prelude::*, px,
};
use dsh_ui_prelude::locale::Catalog;
use dsh_ui_prelude::{ActiveTheme, Locale, icon};

use super::locales;
use super::model::{
    TerminalIssue, TerminalStatus, TerminalViewState, status_locale_key, terminal_status,
};
use super::theme::{TerminalTheme, color_channels, cursor_colors, resolve_cell_color};

fn css_rgba(color: &str) -> Option<Rgba> {
    let [red, green, blue, alpha] = color_channels(color)?;
    Some(Rgba {
        r: red / 255.0,
        g: green / 255.0,
        b: blue / 255.0,
        a: (alpha / 255.0).clamp(0.0, 1.0),
    })
}

fn rgba_css(color: Rgba) -> String {
    format!(
        "rgb({}, {}, {})",
        (color.r * 255.0).round() as u8,
        (color.g * 255.0).round() as u8,
        (color.b * 255.0).round() as u8
    )
}

fn concrete_cell_color(
    color: TerminalCellColor,
    foreground: bool,
    bold: bool,
    theme: &TerminalTheme,
    default_foreground: Rgba,
    default_background: Rgba,
) -> Rgba {
    let fallback = if foreground {
        default_foreground
    } else {
        default_background
    };
    let resolved = resolve_cell_color(
        color,
        foreground,
        bold,
        theme,
        &rgba_css(default_foreground),
        &rgba_css(default_background),
    );
    css_rgba(&resolved).unwrap_or(fallback)
}

#[derive(Clone, Copy, PartialEq)]
struct TerminalRunKey {
    foreground: Rgba,
    background: Rgba,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
}

fn run_highlight(key: TerminalRunKey) -> HighlightStyle {
    HighlightStyle {
        color: Some(key.foreground.into()),
        font_weight: key.bold.then_some(FontWeight::BOLD),
        font_style: key.italic.then_some(FontStyle::Italic),
        background_color: Some(key.background.into()),
        underline: key.underline.then_some(UnderlineStyle {
            thickness: px(1.0),
            ..Default::default()
        }),
        fade_out: key.dim.then_some(0.7),
        ..Default::default()
    }
}

/// Convert one physical styled row to GPUI rich text without embedding or re-running an emulator.
/// Runs are coalesced only when their fully resolved colors and SGR attributes match.
pub fn terminal_row_styled_text(
    row: &TerminalRow,
    theme: &TerminalTheme,
    default_foreground: Rgba,
    default_background: Rgba,
) -> StyledText {
    let mut text = String::new();
    let mut highlights = Vec::new();
    let mut current: Option<(TerminalRunKey, usize)> = None;
    for cell in &row.cells {
        if cell.continuation {
            continue;
        }
        let mut foreground = concrete_cell_color(
            cell.style.foreground,
            true,
            cell.style.bold,
            theme,
            default_foreground,
            default_background,
        );
        let mut background = concrete_cell_color(
            cell.style.background,
            false,
            false,
            theme,
            default_foreground,
            default_background,
        );
        if cell.style.inverse {
            std::mem::swap(&mut foreground, &mut background);
        }
        let key = TerminalRunKey {
            foreground,
            background,
            bold: cell.style.bold,
            dim: cell.style.dim,
            italic: cell.style.italic,
            underline: cell.style.underline,
        };
        let cell_text = if cell.text.is_empty() {
            " "
        } else {
            cell.text.as_str()
        };
        if let Some((active, start)) = current {
            if active == key {
                text.push_str(cell_text);
                continue;
            }
            let end = text.len();
            if start < end {
                highlights.push((start..end, run_highlight(active)));
            }
            current = Some((key, end));
            text.push_str(cell_text);
        } else {
            current = Some((key, text.len()));
            text.push_str(cell_text);
        }
    }
    if let Some((active, start)) = current {
        let end = text.len();
        if start < end {
            highlights.push((start..end, run_highlight(active)));
        }
    }
    if text.is_empty() {
        text.push(' ');
    }
    StyledText::new(SharedString::from(text)).with_highlights(highlights)
}

/// Cursor fill/accent following the oracle contrast rule after OSC 12 and product-theme defaults.
pub fn terminal_cursor_colors(
    theme: &TerminalTheme,
    default_foreground: Rgba,
    default_background: Rgba,
) -> (Rgba, Rgba) {
    let background = theme
        .default_color(false)
        .unwrap_or_else(|| rgba_css(default_background));
    let preferred = theme
        .cursor()
        .map(str::to_owned)
        .unwrap_or_else(|| rgba_css(default_foreground));
    let (fill, accent) = cursor_colors(&background, &preferred);
    (
        css_rgba(&fill).unwrap_or(default_foreground),
        css_rgba(&accent).unwrap_or(default_background),
    )
}

/// Rows exposed to the render adapter. Scrollback rows are first; viewport rows retain physical line heights.
pub fn terminal_visible_rows(screen: &TerminalStyledScreen) -> &[TerminalRow] {
    &screen.rows
}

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
                .children(
                    terminal_visible_rows(&state.styled_screen)
                        .iter()
                        .map(|row| {
                            div()
                                .h(px(18.0))
                                .whitespace_nowrap()
                                .child(terminal_row_styled_text(
                                    row,
                                    &state.theme,
                                    p.alias_label_primary,
                                    p.alias_bg_layer_1,
                                ))
                                .into_any_element()
                        }),
                ),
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
