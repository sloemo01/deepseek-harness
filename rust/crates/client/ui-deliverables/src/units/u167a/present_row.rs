//! Native `present` tool row: status, streamed argument fallback, expandable
//! durable output, and inspect action.

use std::rc::Rc;

use crate::units::u167a::foundation::{
    ActiveTheme, Locale,
    gpui::{App, ClickEvent, Context, Render, ScrollHandle, Window, div, prelude::*, px},
    icon,
};
use dsh_prelude::serde_json;

use super::locales;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentState {
    Preparing,
    Running,
    Ok,
    Error,
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentToolError {
    pub name: String,
    pub code: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresentResultBlock {
    Text(String),
    Structured(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresentCall {
    Preparing,
    Started {
        args_raw: Option<String>,
    },
    Settled {
        args_raw: Option<String>,
        is_error: bool,
        error: Option<PresentToolError>,
        content: Vec<PresentResultBlock>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentModel {
    pub state: PresentState,
    pub paths: String,
    pub details: String,
}

/// Partial streaming JSON remains visible verbatim until it parses.
pub fn file_names(raw: &str) -> String {
    let Ok(args) = serde_json::from_str::<serde_json::Value>(raw) else {
        return raw.to_owned();
    };
    let Some(files) = args.get("files").and_then(|v| v.as_array()) else {
        return raw.to_owned();
    };
    files
        .iter()
        .filter_map(|file| file.get("path").and_then(|v| v.as_str()))
        .collect::<Vec<_>>()
        .join(", ")
}

impl PresentCall {
    pub fn model(&self) -> PresentModel {
        match self {
            Self::Preparing => PresentModel {
                state: PresentState::Preparing,
                paths: String::new(),
                details: String::new(),
            },
            Self::Started { args_raw } => PresentModel {
                state: PresentState::Running,
                paths: file_names(args_raw.as_deref().unwrap_or("")),
                details: String::new(),
            },
            Self::Settled {
                args_raw,
                is_error,
                error,
                content,
            } => {
                let output = content
                    .iter()
                    .map(|part| match part {
                        PresentResultBlock::Text(text) | PresentResultBlock::Structured(text) => {
                            text.as_str()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let details = if !output.is_empty() {
                    output
                } else if let Some(error) = error {
                    format!("{}: {}", error.name, error.code)
                } else {
                    String::new()
                };
                PresentModel {
                    state: if error.as_ref().is_some_and(|e| e.code == "interrupted") {
                        PresentState::Stopped
                    } else if *is_error {
                        PresentState::Error
                    } else {
                        PresentState::Ok
                    },
                    paths: file_names(args_raw.as_deref().unwrap_or("")),
                    details,
                }
            }
        }
    }
}

pub type Inspect = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct PresentRowView {
    model: PresentModel,
    inspect: Option<Inspect>,
    expanded: bool,
    scroll: ScrollHandle,
    locale: Locale,
}

impl PresentRowView {
    pub fn new(call: &PresentCall, inspect: Option<Inspect>, locale: Locale) -> Self {
        Self {
            model: call.model(),
            inspect,
            expanded: false,
            scroll: ScrollHandle::new(),
            locale,
        }
    }

    pub fn update(&mut self, call: &PresentCall, inspect: Option<Inspect>, cx: &mut Context<Self>) {
        let next = call.model();
        if next.details.is_empty() || self.model.details != next.details && !self.expanded {
            self.scroll = ScrollHandle::new();
        }
        self.model = next;
        self.inspect = inspect;
        cx.notify();
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        if !self.model.details.is_empty() {
            self.expanded = !self.expanded;
            if !self.expanded {
                self.scroll = ScrollHandle::new();
            }
            cx.notify();
        }
    }
}

impl Render for PresentRowView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let ty = theme.typography.clone();
        let locale = self.locale;
        let t = |key| locales::message(locale, key);
        let expandable = !self.model.details.is_empty();
        let open = self.expanded && expandable;
        let running = matches!(
            self.model.state,
            PresentState::Preparing | PresentState::Running
        );
        let status_key = match self.model.state {
            PresentState::Preparing => "row.preparing",
            PresentState::Running => "row.running",
            PresentState::Ok => "row.ok",
            PresentState::Error => "row.error",
            PresentState::Stopped => "row.stopped",
        };
        let mut row = div()
            .id("present-summary")
            .flex()
            .items_center()
            .min_w_0()
            .h(px(24.0 + ty.delta()))
            .overflow_hidden()
            .font_family(ty.text_family.clone())
            .text_size(px(ty.secondary_size()))
            .line_height(px(24.0 + ty.delta()))
            .text_color(if self.model.state == PresentState::Error {
                p.alias_state_error_primary
            } else {
                p.alias_label_secondary
            })
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(16.0 + ty.delta()))
                    .mr(px(6.0))
                    .child(icon("deliver-doc").size(14.0 + ty.delta())),
            )
            .child(div().flex_none().whitespace_nowrap().child(t("row.title")))
            .child(
                div()
                    .flex_none()
                    .size(px(2.0))
                    .rounded(px(1.0))
                    .mx(px(8.0))
                    .bg(p.alias_label_caption),
            )
            .child(div().flex_none().whitespace_nowrap().child(t(status_key)))
            .child(
                div()
                    .min_w_0()
                    .ml(px(8.0))
                    .truncate()
                    .child(self.model.paths.clone()),
            );
        if expandable {
            row = row
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                    if !event.is_keyboard() {
                        this.toggle(cx);
                    }
                }));
        }
        let mut card = div().flex().flex_col().child(row);
        if open {
            let body = div()
                .m(px(8.0))
                .p(px(12.0))
                .rounded(px(16.0))
                .bg(p.alias_bg_layer_1)
                .font_family(ty.text_family.clone())
                .text_size(px(12.0))
                .text_color(p.alias_label_secondary)
                .whitespace_normal()
                .child(self.model.details.clone());
            card = card.child(
                div()
                    .id("present-output-scroll")
                    .max_h(px(360.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(body),
            );
            if let Some(inspect) = self.inspect.clone() {
                card = card.child(
                    div()
                        .id("present-inspect")
                        .items_start()
                        .px(px(0.0))
                        .py(px(4.0))
                        .text_size(px(12.0))
                        .text_color(p.alias_link)
                        .cursor_pointer()
                        .child(t("row.inspect"))
                        .on_click(move |_, window, cx| inspect(window, cx)),
                );
            }
        }
        let _ = running;
        card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_keep_partial_json_verbatim() {
        assert_eq!(
            file_names(r#"{"files":[{"path":"a"},{"path":"b"}]}"#),
            "a, b"
        );
        assert_eq!(
            file_names(r#"{"files":[{"path":"a""#),
            r#"{"files":[{"path":"a""#
        );
        assert_eq!(file_names("plain"), "plain");
    }
}
