//! GPUI implementation of the three transcript-preference Settings rows.

use std::sync::Arc;

use dsh_ui_prelude::gpui::{
    App, ClickEvent, Context, Div, IntoElement, ParentElement, Render, SharedString, Stateful,
    Styled, Window, div, prelude::*, px, relative,
};
use dsh_ui_prelude::icons::icon;
use dsh_ui_prelude::locale::Catalog;
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::theme::ActiveTheme;

use crate::units::u115a::settings::{CollapseTiming, FoldedReplies, TranscriptViewMode};

use super::preference_row::preference_row;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranscriptPreference {
    Mode,
    CollapseTiming,
    FoldedReplies,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreferenceOption {
    pub id: &'static str,
    pub label: SharedString,
}

/// Selection published after the menu closes; the view restores focus to the
/// selector by keeping the same stateful GPUI element identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranscriptPreferenceSelection {
    Mode(TranscriptViewMode),
    CollapseTiming(CollapseTiming),
    FoldedReplies(FoldedReplies),
}

pub type TranscriptSelectionHandler =
    Arc<dyn Fn(TranscriptPreferenceSelection, &mut Window, &mut App) + Send + Sync + 'static>;

/// Stateful native Settings rows. `open` is per row, matching the three
/// independent React local states in `TranscriptViewRow`.
pub struct TranscriptViewRowView {
    pub mode: TranscriptViewMode,
    pub collapse_timing: CollapseTiming,
    pub folded_replies: FoldedReplies,
    pub width: f32,
    pub custom_titlebar: bool,
    pub open: Option<TranscriptPreference>,
    pub on_select: TranscriptSelectionHandler,
}

/// Translate through Chat's owned dictionaries. The shell locale service does
/// not yet expose a runtime namespace-registration hook, so the row keeps the
/// same active-locale → English → zh fallback locally.
fn chat_t(cx: &App, key: &str) -> SharedString {
    crate::units::u115a::locale::lookup(cx.global::<Catalog>().locale(), key)
        .unwrap_or(key)
        .to_owned()
        .into()
}

fn mode_key(mode: TranscriptViewMode) -> &'static str {
    match mode {
        TranscriptViewMode::Compact => "settings.transcript.compact",
        TranscriptViewMode::Standard => "settings.transcript.standard",
        TranscriptViewMode::Detailed => "settings.transcript.detailed",
        TranscriptViewMode::Verbose => "settings.transcript.verbose",
    }
}

fn timing_key(timing: CollapseTiming) -> &'static str {
    match timing {
        CollapseTiming::Completion => "settings.collapse.completion",
        CollapseTiming::NextInput => "settings.collapse.nextInput",
    }
}

fn replies_key(replies: FoldedReplies) -> &'static str {
    match replies {
        FoldedReplies::All => "settings.foldedReplies.all",
        FoldedReplies::Final => "settings.foldedReplies.final",
    }
}

impl TranscriptViewRowView {
    pub fn new(on_select: TranscriptSelectionHandler) -> Self {
        Self {
            mode: TranscriptViewMode::default(),
            collapse_timing: CollapseTiming::default(),
            folded_replies: FoldedReplies::default(),
            width: 1024.0,
            custom_titlebar: cfg!(target_os = "windows"),
            open: None,
            on_select,
        }
    }

    fn options(&self, preference: TranscriptPreference, cx: &App) -> Vec<PreferenceOption> {
        match preference {
            TranscriptPreference::Mode => TranscriptViewMode::ALL
                .iter()
                .map(|mode| PreferenceOption {
                    id: mode.as_str(),
                    label: chat_t(cx, mode_key(*mode)),
                })
                .collect(),
            TranscriptPreference::CollapseTiming => CollapseTiming::ALL
                .iter()
                .map(|timing| PreferenceOption {
                    id: timing.as_str(),
                    label: chat_t(cx, timing_key(*timing)),
                })
                .collect(),
            TranscriptPreference::FoldedReplies => FoldedReplies::ALL
                .iter()
                .map(|replies| PreferenceOption {
                    id: replies.as_str(),
                    label: chat_t(cx, replies_key(*replies)),
                })
                .collect(),
        }
    }

    fn selected_id(&self, preference: TranscriptPreference) -> &'static str {
        match preference {
            TranscriptPreference::Mode => self.mode.as_str(),
            TranscriptPreference::CollapseTiming => self.collapse_timing.as_str(),
            TranscriptPreference::FoldedReplies => self.folded_replies.as_str(),
        }
    }

    fn selection(
        preference: TranscriptPreference,
        id: &str,
    ) -> Option<TranscriptPreferenceSelection> {
        match preference {
            TranscriptPreference::Mode => Some(TranscriptPreferenceSelection::Mode(match id {
                "compact" => TranscriptViewMode::Compact,
                "standard" => TranscriptViewMode::Standard,
                "detailed" => TranscriptViewMode::Detailed,
                "verbose" => TranscriptViewMode::Verbose,
                _ => return None,
            })),
            TranscriptPreference::CollapseTiming => {
                Some(TranscriptPreferenceSelection::CollapseTiming(match id {
                    "completion" => CollapseTiming::Completion,
                    "next-input" => CollapseTiming::NextInput,
                    _ => return None,
                }))
            }
            TranscriptPreference::FoldedReplies => {
                Some(TranscriptPreferenceSelection::FoldedReplies(match id {
                    "all" => FoldedReplies::All,
                    "final" => FoldedReplies::Final,
                    _ => return None,
                }))
            }
        }
    }

    fn selector(
        &mut self,
        preference: TranscriptPreference,
        selected_label: SharedString,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(match preference {
                TranscriptPreference::Mode => "transcript-view-selector",
                TranscriptPreference::CollapseTiming => "collapse-timing-selector",
                TranscriptPreference::FoldedReplies => "folded-replies-selector",
            })
            .flex()
            .items_center()
            .gap(px(12.0))
            .h(px(36.0))
            .px(px(14.0))
            .rounded(px(radius::MD))
            .bg(cx.theme().palette.alias_bg_module_platform)
            .text_size(px(14.0))
            .line_height(px(22.0))
            .text_color(cx.theme().palette.alias_label_primary)
            .focusable()
            .tab_index(0)
            .cursor_pointer()
            .child(selected_label)
            .child(icon("chevron-down-outline").size(16.0))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.open = if this.open == Some(preference) {
                    None
                } else {
                    Some(preference)
                };
                cx.notify();
            }))
    }

    fn menu(
        &mut self,
        preference: TranscriptPreference,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        (self.open == Some(preference)).then(|| {
            let p = cx.theme().palette;
            let selected = self.selected_id(preference);
            let mut items = div().flex().flex_col();
            for option in self.options(preference, cx) {
                let is_selected = option.id == selected;
                let id = option.id;
                let on_select = self.on_select.clone();
                items = items.child(
                    div()
                        .id(SharedString::from(format!(
                            "transcript-preference-option-{id}"
                        )))
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(8.0))
                        .cursor_pointer()
                        .text_color(if is_selected {
                            p.alias_label_primary
                        } else {
                            p.alias_label_secondary
                        })
                        .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                        .child(option.label)
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.open = None;
                            cx.notify();
                            if let Some(selection) =
                                TranscriptViewRowView::selection(preference, id)
                            {
                                (on_select)(selection, window, cx);
                            }
                        })),
                );
            }
            div()
                .id(match preference {
                    TranscriptPreference::Mode => "transcript-view-menu",
                    TranscriptPreference::CollapseTiming => "collapse-timing-menu",
                    TranscriptPreference::FoldedReplies => "folded-replies-menu",
                })
                .absolute()
                .top(relative(1.0))
                .right_0()
                .mt(px(4.0))
                .p(px(4.0))
                .flex()
                .flex_col()
                .min_w(px(180.0))
                .rounded(px(radius::MD))
                .bg(p.menu_surface_fill)
                .shadow(cx.theme().elevation_soft(p.alias_border_l3))
                .child(items)
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.open = None;
                    cx.notify();
                }))
        })
    }

    fn row(
        &mut self,
        preference: TranscriptPreference,
        title_key: &'static str,
        description_key: &'static str,
        selected_key: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let selector = self.selector(preference, chat_t(cx, selected_key), cx);
        let menu = self.menu(preference, cx);
        let trailing = div()
            .relative()
            .child(selector)
            .when_some(menu, |row, menu| row.child(menu));
        preference_row(
            chat_t(cx, title_key),
            chat_t(cx, description_key),
            trailing,
            self.width,
            self.custom_titlebar,
            cx,
        )
    }
}

impl Render for TranscriptViewRowView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = self.row(
            TranscriptPreference::Mode,
            "settings.transcript.title",
            "settings.transcript.description",
            mode_key(self.mode),
            cx,
        );
        let timing = self.row(
            TranscriptPreference::CollapseTiming,
            "settings.collapse.title",
            "settings.collapse.description",
            timing_key(self.collapse_timing),
            cx,
        );
        let mut rows = div().flex().flex_col().child(mode).child(timing);
        if self.mode != TranscriptViewMode::Verbose {
            rows = rows.child(self.row(
                TranscriptPreference::FoldedReplies,
                "settings.foldedReplies.title",
                "settings.foldedReplies.description",
                replies_key(self.folded_replies),
                cx,
            ));
        }
        rows
    }
}
