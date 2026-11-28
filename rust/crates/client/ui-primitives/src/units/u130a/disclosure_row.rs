//! Controlled disclosure row interaction model and renderer.

use std::sync::Arc;

use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::{
        AnyElement, Context, FontWeight, IntoElement, KeyDownEvent, Render, SharedString, Window,
        prelude::*,
    },
    px,
};

use crate::units::u130a::css_contracts::disclosure_row as metrics;

pub type DisclosureToggle = Arc<dyn Fn(bool) + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisclosureKeyAction {
    Toggle,
    None,
}

/// Enter and Space toggle only when the row itself is the disclosure target;
/// every other key is owned by children/outside controls.
pub fn disclosure_key_action(key: &str, row_expands: bool) -> DisclosureKeyAction {
    if row_expands
        && (key == "enter" || key == "Enter" || key == " " || key == "space" || key == "Space")
    {
        DisclosureKeyAction::Toggle
    } else {
        DisclosureKeyAction::None
    }
}

pub fn row_expands(expandable: bool, expand_on_row_click: bool) -> bool {
    expandable && expand_on_row_click
}

#[derive(Clone)]
pub struct DisclosureRowProps {
    pub title: SharedString,
    pub subtitle: Option<SharedString>,
    pub expanded: bool,
    pub expandable: bool,
    pub expand_on_row_click: bool,
    pub shimmer: bool,
    pub accessory: Option<SharedString>,
    pub content: Option<SharedString>,
    pub on_toggle: Option<DisclosureToggle>,
}

impl DisclosureRowProps {
    pub fn simple(title: impl Into<SharedString>, content: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            subtitle: None,
            expanded: false,
            expandable: true,
            expand_on_row_click: true,
            shimmer: false,
            accessory: None,
            content: Some(content.into()),
            on_toggle: None,
        }
    }
}

pub struct DisclosureRowView {
    pub props: DisclosureRowProps,
    hovered: bool,
}

impl DisclosureRowView {
    pub fn new(props: DisclosureRowProps) -> Self {
        Self {
            props,
            hovered: false,
        }
    }

    pub fn row_expands(&self) -> bool {
        row_expands(self.props.expandable, self.props.expand_on_row_click)
    }

    pub fn chevron_visible(&self) -> bool {
        self.props.expandable && (self.props.expanded || self.hovered || !self.row_expands())
    }

    pub fn toggle(&self) {
        if self.props.expandable {
            if let Some(toggle) = &self.props.on_toggle {
                toggle(!self.props.expanded);
            }
        }
    }

    pub fn key_down(&mut self, event: &KeyDownEvent) -> bool {
        if disclosure_key_action(event.keystroke.key.as_str(), self.row_expands())
            == DisclosureKeyAction::Toggle
        {
            self.toggle();
            true
        } else {
            false
        }
    }
}

impl Render for DisclosureRowView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let expanded = self.props.expanded;
        let chevron_visible = self.chevron_visible();
        let interactive = self.row_expands();
        let mut header = div()
            .id("disclosure-row")
            .min_h(px(metrics::ROW_HEIGHT))
            .px(px(metrics::PADDING_X))
            .py(px(5.0))
            .flex()
            .items_center()
            .gap(px(metrics::GAP))
            .when(interactive, |row| row.cursor_pointer().focusable())
            .child(
                div()
                    .w(px(metrics::CHEVRON_BOX))
                    .h(px(metrics::CHEVRON_BOX))
                    .flex_none()
                    .text_color(p.alias_label_tertiary)
                    .when(chevron_visible, |icon| {
                        icon.child(if expanded { "⌄" } else { "›" })
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(metrics::FONT_SIZE))
                            .line_height(px(metrics::LINE_HEIGHT))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if self.props.shimmer {
                                p.alias_label_tertiary
                            } else {
                                p.alias_label_primary
                            })
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(self.props.title.clone()),
                    )
                    .when_some(self.props.subtitle.clone(), |column, subtitle| {
                        column.child(
                            div()
                                .text_size(px(12.0))
                                .line_height(px(17.0))
                                .text_color(p.alias_label_tertiary)
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(subtitle),
                        )
                    }),
            )
            .when_some(self.props.accessory.clone(), |row, accessory| {
                row.child(
                    div()
                        .flex_none()
                        .text_color(p.alias_label_secondary)
                        .child(accessory),
                )
            })
            .on_hover(cx.listener(|this, hovered, _, cx| {
                this.hovered = *hovered;
                cx.notify();
            }));
        if interactive {
            header = header.on_click(cx.listener(|this, _, _, _| this.toggle()));
        }
        let mut root = div().child(header);
        if expanded {
            if let Some(content) = self.props.content.clone() {
                root = root.child(
                    div()
                        .pl(px(metrics::PADDING_X + metrics::CHEVRON_BOX + metrics::GAP))
                        .pr(px(metrics::PADDING_X))
                        .pb(px(metrics::PADDING_X))
                        .text_color(p.alias_label_secondary)
                        .child(content),
                );
            }
        }
        root
    }
}

/// Quote-preview clipping behavior and native card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuotePreviewModel {
    pub clipped: bool,
    pub popover_open: bool,
    pub removed: bool,
}

impl QuotePreviewModel {
    /// DOM oracle comparison: horizontal overflow exists iff `scroll_width > client_width`.
    pub fn measure(scroll_width: f32, client_width: f32) -> Self {
        Self {
            clipped: scroll_width > client_width,
            popover_open: false,
            removed: false,
        }
    }

    pub fn summary_hoverable(&self, is_summary: bool) -> bool {
        is_summary || self.clipped
    }

    pub fn remove(&mut self) {
        self.removed = true;
    }
}

pub const QUOTE_MARK_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="8" viewBox="0 0 10 8"><path d="M3.94 7.2c-.58 0-1.1-.13-1.55-.4-.45-.26-.8-.63-1.05-1.1-.25-.47-.38-1.01-.38-1.62 0-.75.19-1.43.58-2.04C1.93 1.43 2.5.94 3.25.56c.75-.37 1.62-.56 2.6-.56v1.28c-.61.06-1.11.23-1.5.52-.39.28-.61.66-.66 1.12h2.02v4.28H3.94Zm6 0c-.58 0-1.1-.13-1.55-.4-.45-.26-.8-.63-1.05-1.1-.25-.47-.38-1.01-.38-1.62 0-.75.19-1.43.58-2.04.39-.61.96-1.1 1.71-1.48.75-.37 1.62-.56 2.6-.56v1.28c-.61.06-1.11.23-1.5.52-.39.28-.61.66-.66 1.12h2.02v4.28H9.94Z" transform="scale(.45)"/></svg>"#;

pub struct QuotePreviewView {
    pub text: SharedString,
    pub summary: bool,
    pub removable: bool,
    pub model: QuotePreviewModel,
    pub on_remove: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl QuotePreviewView {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            summary: false,
            removable: false,
            model: QuotePreviewModel {
                clipped: false,
                popover_open: false,
                removed: false,
            },
            on_remove: None,
        }
    }
}

impl Render for QuotePreviewView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let hoverable = self.model.summary_hoverable(self.summary);
        div()
            .id("quote-preview")
            .flex()
            .items_center()
            .gap(px(4.0))
            .max_w_full()
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(4.0))
            .bg(p.alias_markdown_inline_code)
            .when(hoverable, |row| row.cursor_pointer())
            .child(div().w(px(10.0)).h(px(8.0)).child("❝"))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(12.0))
                    .text_color(p.alias_label_secondary)
                    .child(self.text.clone()),
            )
            .when(self.removable, |row| {
                row.child(
                    div()
                        .id("quote-remove")
                        .cursor_pointer()
                        .text_color(p.alias_label_tertiary)
                        .child("×")
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.model.remove();
                            if let Some(remove) = &this.on_remove {
                                remove();
                            }
                        })),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disclosure_keys_match_oracle() {
        assert_eq!(
            disclosure_key_action("Enter", true),
            DisclosureKeyAction::Toggle
        );
        assert_eq!(
            disclosure_key_action(" ", true),
            DisclosureKeyAction::Toggle
        );
        assert_eq!(
            disclosure_key_action("Enter", false),
            DisclosureKeyAction::None
        );
        assert_eq!(disclosure_key_action("a", true), DisclosureKeyAction::None);
    }

    #[test]
    fn quote_overflow_and_summary_hover_rules() {
        assert!(QuotePreviewModel::measure(101.0, 100.0).clipped);
        assert!(!QuotePreviewModel::measure(100.0, 100.0).clipped);
        assert!(QuotePreviewModel::measure(10.0, 100.0).summary_hoverable(true));
        assert!(!QuotePreviewModel::measure(10.0, 100.0).summary_hoverable(false));
    }
}
