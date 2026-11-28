//! Native GPUI Right-Sidebar Interactive Terminal (`sidebarTerminal`).
//!
//! Mirrors `packages/client/ui-sidebar-terminal/src/client`:
//! - Terminal tab lifecycle (Connecting, Running, Exited(code), Disconnected, Error).
//! - Scrollback ring buffer with ANSI-stripped line projection, clear, copy, reconnect, and kill.
//! - GPUI view: `render_terminal_body` with status bar, output viewport, and quick actions.

pub mod locales;

use std::collections::VecDeque;
use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    App, Div, FontWeight, MouseButton, ScrollHandle, SharedString, Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale, icon, metrics::radius};

pub const LOCALE_NAMESPACE: &str = "sidebarTerminal";
pub const TERMINAL_KIND: &str = "terminal";
pub const TERMINAL_ID: &str = "dsh.sidebar-right.terminal";
pub const DEFAULT_SCROLLBACK_LIMIT: usize = 5_000;

pub fn t(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key)
        .or_else(|| locales::lookup(Locale::En, key))
        .unwrap_or("")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalStatus {
    Connecting,
    Running,
    Exited(i32),
    Disconnected,
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalState {
    pub terminal_id: String,
    pub title: String,
    pub cwd: String,
    pub cols: u16,
    pub rows: u16,
    pub status: TerminalStatus,
    pub scrollback: VecDeque<String>,
    pub scrollback_limit: usize,
    pub pending_input: String,
}

impl TerminalState {
    pub fn new(terminal_id: impl Into<String>, cwd: impl Into<String>) -> Self {
        Self {
            terminal_id: terminal_id.into(),
            title: "Terminal".into(),
            cwd: cwd.into(),
            cols: 80,
            rows: 24,
            status: TerminalStatus::Connecting,
            scrollback: VecDeque::new(),
            scrollback_limit: DEFAULT_SCROLLBACK_LIMIT,
            pending_input: String::new(),
        }
    }

    pub fn push_output(&mut self, chunk: &str) {
        for line in chunk.split('\n') {
            let clean = strip_ansi(line.trim_end_matches('\r'));
            if self.scrollback.len() >= self.scrollback_limit {
                self.scrollback.pop_front();
            }
            self.scrollback.push_back(clean);
        }
    }

    pub fn clear(&mut self) {
        self.scrollback.clear();
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.cols = cols.max(20);
        self.rows = rows.max(5);
    }
}

/// Strip CSI ANSI escape sequences for clean plain-text projection and clipboard copy.
pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if ('@'..='~').contains(&next) {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalAction {
    SendInput(String),
    Clear,
    Restart,
    Kill,
    CopySelection,
    Resize { cols: u16, rows: u16 },
}

pub type Dispatch = Rc<dyn Fn(TerminalAction, &mut Window, &mut App)>;

pub fn render_terminal_body(
    state: &TerminalState,
    _scroll: &ScrollHandle,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let d_clear = Rc::clone(dispatch);
    let d_restart = Rc::clone(dispatch);
    let d_kill = Rc::clone(dispatch);

    let (status_label, status_color) = match &state.status {
        TerminalStatus::Connecting => (
            t(locale, "status.connecting").to_string(),
            p.alias_label_tertiary,
        ),
        TerminalStatus::Running => (
            t(locale, "status.running").to_string(),
            p.alias_brand_primary,
        ),
        TerminalStatus::Exited(code) => (format!("exit {code}"), p.alias_label_tertiary),
        TerminalStatus::Disconnected => (
            t(locale, "status.disconnected").to_string(),
            p.alias_label_tertiary,
        ),
        TerminalStatus::Error(msg) => (msg.clone(), p.alias_interactive_bg_hover_danger),
    };

    let toolbar = div()
        .flex()
        .items_center()
        .justify_between()
        .h(px(36.0))
        .px(px(12.0))
        .border_b_1()
        .border_color(p.alias_border_l1)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .child(
                    div()
                        .w(px(7.0))
                        .h(px(7.0))
                        .rounded(px(radius::PILL))
                        .bg(status_color),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.alias_label_primary)
                        .truncate()
                        .child(SharedString::from(state.cwd.clone())),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(p.alias_label_tertiary)
                        .child(SharedString::from(status_label)),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .id("terminal-clear-btn")
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(24.0))
                        .h(px(24.0))
                        .rounded(px(radius::XS))
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                            d_clear(TerminalAction::Clear, w, cx);
                        })
                        .child(
                            icon("trash-outline")
                                .size(13.0)
                                .color(p.alias_label_secondary),
                        ),
                )
                .child(
                    div()
                        .id("terminal-restart-btn")
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(24.0))
                        .h(px(24.0))
                        .rounded(px(radius::XS))
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                            d_restart(TerminalAction::Restart, w, cx);
                        })
                        .child(
                            icon("refresh-outline")
                                .size(13.0)
                                .color(p.alias_label_secondary),
                        ),
                )
                .child(
                    div()
                        .id("terminal-kill-btn")
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(24.0))
                        .h(px(24.0))
                        .rounded(px(radius::XS))
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.alias_interactive_bg_hover_danger))
                        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                            d_kill(TerminalAction::Kill, w, cx);
                        })
                        .child(
                            icon("close-outline")
                                .size(13.0)
                                .color(p.alias_label_secondary),
                        ),
                ),
        );

    let mut viewport = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(12.0))
        .gap(px(2.0))
        .bg(p.alias_bg_layer_1)
        .overflow_hidden();

    for line in state.scrollback.iter().rev().take(200).rev() {
        viewport = viewport.child(
            div()
                .text_size(px(12.0))
                .text_color(p.alias_label_primary)
                .child(SharedString::from(line.clone())),
        );
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .child(toolbar)
        .child(viewport)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eight_locales_cover_all_keys() {
        for lang in [
            Locale::En,
            Locale::Zh,
            Locale::Ja,
            Locale::Es,
            Locale::Fr,
            Locale::De,
            Locale::Ru,
            Locale::Pt,
        ] {
            for key in locales::KEYS {
                assert!(locales::lookup(lang, key).is_some(), "missing {key}");
            }
        }
    }

    #[test]
    fn terminal_strips_ansi_and_enforces_scrollback_limit() {
        let mut term = TerminalState::new("t1", "/repo");
        term.scrollback_limit = 2;
        term.push_output("\x1b[32mline1\x1b[0m\nline2\nline3");
        let lines: Vec<&str> = term.scrollback.iter().map(|s| s.as_str()).collect();
        assert_eq!(lines, vec!["line2", "line3"]);
    }
}
