//! Native GPUI Subagent Run Cards & Inspector (`subagent`).
//!
//! Mirrors `packages/client/ui-subagent/src/client`:
//! - Subagent invocation status (`Running`, `Completed`, `Failed`, `Cancelled`).
//! - Expandable summary card with model badge, step/tool count, duration, and cancel/inspect actions.

pub mod locales;

use std::collections::BTreeSet;
use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    App, Div, ElementId, FontWeight, MouseButton, SharedString, Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale, icon, metrics::radius};

pub const LOCALE_NAMESPACE: &str = "subagent";

pub fn t(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key)
        .or_else(|| locales::lookup(Locale::En, key))
        .unwrap_or("")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubagentRunStatus {
    Running,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentRunRecord {
    pub id: String,
    pub title: String,
    pub prompt_preview: String,
    pub model_label: Option<String>,
    pub status: SubagentRunStatus,
    pub tool_calls: u32,
    pub duration_ms: Option<u64>,
    pub result_summary: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubagentViewState {
    pub expanded_ids: BTreeSet<String>,
}

impl SubagentViewState {
    pub fn toggle_expanded(&mut self, id: &str) {
        if !self.expanded_ids.remove(id) {
            self.expanded_ids.insert(id.to_string());
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubagentAction {
    ToggleExpanded(String),
    InspectTranscript(String),
    Cancel(String),
}

pub type Dispatch = Rc<dyn Fn(SubagentAction, &mut Window, &mut App)>;

pub fn render_subagent_card(
    run: &SubagentRunRecord,
    expanded: bool,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let id_toggle = run.id.clone();
    let d_toggle = Rc::clone(dispatch);
    let id_open = run.id.clone();
    let d_open = Rc::clone(dispatch);
    let id_cancel = run.id.clone();
    let d_cancel = Rc::clone(dispatch);

    let (status_glyph, status_color) = match run.status {
        SubagentRunStatus::Running => ("clock-outline", p.alias_brand_primary),
        SubagentRunStatus::Completed => ("check-circle-fill", p.alias_brand_primary),
        SubagentRunStatus::Failed => ("close-circle-fill", p.alias_interactive_bg_hover_danger),
        SubagentRunStatus::Cancelled => ("close-outline", p.alias_label_tertiary),
    };

    let mut card = div()
        .flex()
        .flex_col()
        .rounded(px(radius::MD))
        .border_1()
        .border_color(p.alias_border_l2)
        .bg(p.alias_bg_layer_1)
        .overflow_hidden();

    let header = div()
        .id(ElementId::Name(SharedString::from(format!(
            "subagent-card-{}",
            run.id
        ))))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(10.0))
        .cursor_pointer()
        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
            d_toggle(SubagentAction::ToggleExpanded(id_toggle.clone()), w, cx);
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .child(icon(status_glyph).size(15.0).color(status_color))
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.alias_label_primary)
                        .truncate()
                        .child(SharedString::from(run.title.clone())),
                )
                .when_some(run.model_label.clone(), |el, model| {
                    el.child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(radius::PILL))
                            .bg(p.alias_bg_layer_2)
                            .text_size(px(11.0))
                            .text_color(p.alias_label_tertiary)
                            .child(SharedString::from(model)),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .when(run.status == SubagentRunStatus::Running, |el| {
                    el.child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "subagent-cancel-{}",
                                run.id
                            ))))
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(radius::XS))
                            .bg(p.alias_bg_layer_2)
                            .text_size(px(11.0))
                            .text_color(p.alias_label_secondary)
                            .hover(move |s| s.bg(p.alias_interactive_bg_hover_danger))
                            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                cx.stop_propagation();
                                d_cancel(SubagentAction::Cancel(id_cancel.clone()), w, cx);
                            })
                            .child(t(locale, "cancel")),
                    )
                })
                .child(
                    icon(if expanded {
                        "chevron-down-outline"
                    } else {
                        "chevron-right-outline"
                    })
                    .size(13.0)
                    .color(p.alias_label_tertiary),
                ),
        );

    card = card.child(header);

    if expanded {
        let mut details = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .px(px(12.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(p.alias_border_l1)
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(p.alias_label_secondary)
                    .child(SharedString::from(run.prompt_preview.clone())),
            );
        if let Some(summary) = &run.result_summary {
            details = details.child(
                div()
                    .text_size(px(12.0))
                    .text_color(p.alias_label_primary)
                    .child(SharedString::from(summary.clone())),
            );
        }
        details = details.child(
            div()
                .id(ElementId::Name(SharedString::from(format!(
                    "subagent-inspect-{}",
                    run.id
                ))))
                .text_size(px(12.0))
                .text_color(p.alias_brand_text)
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    d_open(SubagentAction::InspectTranscript(id_open.clone()), w, cx);
                })
                .child(format!("{} tool calls", run.tool_calls)),
        );
        card = card.child(details);
    }

    card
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
    fn toggles_expanded_subagent_cards() {
        let mut s = SubagentViewState::default();
        s.toggle_expanded("sub-1");
        assert!(s.expanded_ids.contains("sub-1"));
        s.toggle_expanded("sub-1");
        assert!(!s.expanded_ids.contains("sub-1"));
    }
}
