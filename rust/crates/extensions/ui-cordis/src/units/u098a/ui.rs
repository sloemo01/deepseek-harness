//! Native GPUI presentation for the Cordis dynamic-plugin surfaces.
//!
//! The structure and measurements follow the React/CSS oracle: cards use the
//! 14px medium title row, 2px separator, status readout, 12px detail text, and
//! 0.5px bordered rounded output/business regions. No browser or WebView is
//! involved; dynamic Package business content enters through a native render callback.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use dsh_ui_prelude::gpui::{
    AnyElement, App, ClipboardItem, Context, FontWeight, Render, SharedString, Timer, Window,
    deferred, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, icon};

use super::card_model::{CordisActionCard, CordisDefineCard, CordisRunCard, CordisToolState};
use super::events::{CordisDynamicPluginId, DynamicCordisInventoryRow};
use super::locales::{CordisLanguage, common_translate, interpolate, translate};
use super::panel::{PanelStatus, RowView, panel_dot_state};
use super::readings::{CardReading, RunReading};

fn tr(language: CordisLanguage, key: &str) -> SharedString {
    SharedString::from(translate(language, key).to_owned())
}

fn state_label_key(state: CordisToolState) -> Option<&'static str> {
    match state {
        CordisToolState::Running => Some("a11y.defining"),
        CordisToolState::Error => Some("a11y.failed"),
        CordisToolState::Stopped => Some("a11y.stopped"),
        CordisToolState::Ok => None,
    }
}

/// Source tab in the expanded definition body.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SourceTab {
    Client,
    Host,
}

/// Native `cordis_define` card.
pub struct CordisDefineRowView {
    pub card: CordisDefineCard,
    pub reading: CardReading,
    pub call_id: String,
    pub language: CordisLanguage,
    pub expanded: bool,
    pub selected_source: SourceTab,
    pub wrap_code: bool,
    pub copied: bool,
    copy_generation: u64,
    pub on_inspect: Option<Rc<dyn Fn()>>,
}

impl CordisDefineRowView {
    pub fn new(
        card: CordisDefineCard,
        reading: CardReading,
        call_id: impl Into<String>,
        language: CordisLanguage,
    ) -> Self {
        let selected_source = if card.client_code.is_some() {
            SourceTab::Client
        } else {
            SourceTab::Host
        };
        Self {
            card,
            reading,
            call_id: call_id.into(),
            language,
            expanded: false,
            selected_source,
            wrap_code: false,
            copied: false,
            copy_generation: 0,
            on_inspect: None,
        }
    }

    pub fn with_inspect(mut self, inspect: Rc<dyn Fn()>) -> Self {
        self.on_inspect = Some(inspect);
        self
    }

    fn active_source(&self) -> SourceTab {
        match self.selected_source {
            SourceTab::Client if self.card.client_code.is_some() => SourceTab::Client,
            SourceTab::Host if self.card.host_code.is_some() => SourceTab::Host,
            _ if self.card.client_code.is_some() => SourceTab::Client,
            _ => SourceTab::Host,
        }
    }
}

impl Render for CordisDefineRowView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let language = self.language;
        let terminal = self.reading == CardReading::Removed;
        let (title_color, secondary, tertiary) = if terminal {
            (
                p.alias_label_caption,
                p.alias_label_caption,
                p.alias_label_caption,
            )
        } else {
            (
                p.alias_state_business_primary,
                p.alias_label_secondary,
                p.alias_label_tertiary,
            )
        };
        let name = self
            .card
            .name
            .clone()
            .unwrap_or_else(|| self.call_id.clone());
        let purpose = self
            .card
            .purpose
            .clone()
            .unwrap_or_else(|| translate(language, "purpose.missing").to_owned());
        let expandable = self.card.host_code.is_some()
            || self.card.client_code.is_some()
            || self.card.output.is_some();
        let open = self.expanded && expandable;
        let mut root = div()
            .id(SharedString::from(format!(
                "cordis-define-{}",
                self.call_id
            )))
            .group("cordis-card")
            .flex()
            .flex_col()
            .when_some(state_label_key(self.card.state), |root, key| {
                root.child(
                    div()
                        .w(px(0.0))
                        .h(px(0.0))
                        .overflow_hidden()
                        .opacity(0.0)
                        .child(tr(language, key)),
                )
            })
            .child(
                div()
                    .id("cordis-define-row")
                    .min_h(px(32.0))
                    .flex()
                    .items_center()
                    .when(expandable, |row| {
                        row.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                            this.expanded = !this.expanded;
                            cx.notify();
                        }))
                    })
                    .child(
                        div()
                            .flex_none()
                            .mr(px(8.0))
                            .text_color(title_color)
                            .child(icon("code-outline").size(14.0)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .line_height(px(24.0))
                            .text_color(title_color)
                            .child(tr(language, "row.defineTitle")),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(2.0))
                            .h(px(2.0))
                            .rounded(px(1.0))
                            .mx(px(8.0))
                            .bg(if terminal {
                                p.alias_label_caption
                            } else {
                                p.alias_state_business_primary
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .max_w(px(240.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(14.0))
                            .line_height(px(24.0))
                            .text_color(if self.card.error_summary.is_some() {
                                p.alias_state_error_primary
                            } else {
                                secondary
                            })
                            .child(self.card.error_summary.clone().unwrap_or(name)),
                    )
                    .when(self.card.error_summary.is_none(), |row| {
                        row.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .ml(px(8.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(13.0))
                                .line_height(px(24.0))
                                .text_color(tertiary)
                                .child(purpose),
                        )
                    })
                    .when(self.card.plugin_id.is_some(), |row| {
                        row.child(
                            div()
                                .flex_none()
                                .ml(px(8.0))
                                .text_size(px(12.0))
                                .line_height(px(24.0))
                                .text_color(p.alias_label_caption)
                                .child(tr(language, self.reading.label_key())),
                        )
                    })
                    .when(expandable, |row| {
                        row.child(
                            div().flex_none().ml(px(4.0)).text_color(title_color).child(
                                icon(if open {
                                    "chevron-down-outline"
                                } else {
                                    "chevron-right-outline"
                                })
                                .size(14.0),
                            ),
                        )
                    }),
            );

        if open {
            let mut body = div().flex().flex_col().ml(px(4.0)).mt(px(4.0)).mb(px(4.0));
            if self.card.host_code.is_some() || self.card.client_code.is_some() {
                let active = self.active_source();
                let active_code = match active {
                    SourceTab::Client => self.card.client_code.clone(),
                    SourceTab::Host => self.card.host_code.clone(),
                };
                body =
                    body.child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .h(px(32.0))
                                    .border_b(px(0.5))
                                    .border_color(p.alias_border_l2)
                                    .child(source_tab(
                                        format!("{}-client", self.call_id),
                                        tr(language, "body.clientCode"),
                                        active == SourceTab::Client,
                                        self.card.client_code.is_some(),
                                        cx,
                                        |this| this.selected_source = SourceTab::Client,
                                    ))
                                    .child(source_tab(
                                        format!("{}-host", self.call_id),
                                        tr(language, "body.hostCode"),
                                        active == SourceTab::Host,
                                        self.card.host_code.is_some(),
                                        cx,
                                        |this| this.selected_source = SourceTab::Host,
                                    )),
                            )
                            .when_some(active_code, |panel, code| {
                                let copied = self.copied;
                                let copy_label = if copied {
                                    tr(language, "body.copied")
                                } else {
                                    tr(language, "body.copy")
                                };
                                let code_for_copy = code.clone();
                                panel.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .h(px(32.0))
                                            .px(px(8.0))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .border_b(px(0.5))
                                            .border_color(p.alias_border_l2)
                                            .child(
                                                div()
                                                    .text_size(px(11.0))
                                                    .line_height(px(16.0))
                                                    .text_color(p.alias_label_caption)
                                                    .child(common_translate(
                                                        language,
                                                        "codeBlock.title",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(2.0))
                                                    .child(
                                                        div()
                                                            .id("cordis-code-wrap")
                                                            .w(px(24.0))
                                                            .h(px(24.0))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .rounded_full()
                                                            .cursor_pointer()
                                                            .text_color(p.alias_label_tertiary)
                                                            .hover(|style| {
                                                                style
                                                                    .bg(p
                                                                        .alias_interactive_bg_hover)
                                                            })
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.wrap_code =
                                                                        !this.wrap_code;
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(
                                                                icon(if self.wrap_code {
                                                                    "nowrap-fill"
                                                                } else {
                                                                    "wrap-fill"
                                                                })
                                                                .size(14.0),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("cordis-code-copy")
                                                            .w(px(24.0))
                                                            .h(px(24.0))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .rounded_full()
                                                            .cursor_pointer()
                                                            .text_color(p.alias_label_tertiary)
                                                            .hover(|style| {
                                                                style
                                                                    .bg(p
                                                                        .alias_interactive_bg_hover)
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    cx.write_to_clipboard(
                                                                        ClipboardItem::new_string(
                                                                            code_for_copy.clone(),
                                                                        ),
                                                                    );
                                                                    this.copied = true;
                                                                    this.copy_generation = this
                                                                        .copy_generation
                                                                        .wrapping_add(1);
                                                                    let generation =
                                                                        this.copy_generation;
                                                                    cx.spawn(async move |view, cx| {
                                                                        Timer::after(
                                                                            Duration::from_millis(
                                                                                1500,
                                                                            ),
                                                                        )
                                                                        .await;
                                                                        let _ = view.update(
                                                                            cx,
                                                                            |this, cx| {
                                                                                if this
                                                                                    .copy_generation
                                                                                    == generation
                                                                                {
                                                                                    this.copied =
                                                                                        false;
                                                                                    cx.notify();
                                                                                }
                                                                            },
                                                                        );
                                                                    })
                                                                    .detach();
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(
                                                                icon(if copied {
                                                                    "check-outline"
                                                                } else {
                                                                    "copy-outline"
                                                                })
                                                                .size(14.0),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.0))
                                                            .text_color(p.alias_label_caption)
                                                            .child(copy_label),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("cordis-define-code-scroll")
                                            .max_h(px(228.0))
                                            .overflow_y_scroll()
                                            .p(px(10.0))
                                            .font_family(cx.theme().typography.code_family.clone())
                                            .text_size(px(12.0))
                                            .line_height(px(18.0))
                                            .text_color(p.alias_label_secondary)
                                            .when(!self.wrap_code, |code| code.whitespace_nowrap())
                                            .child(code),
                                    ),
                            )
                            }),
                    );
            }
            if let Some(output) = &self.card.output {
                body = body.child(output_block(
                    output,
                    self.card.state == CordisToolState::Error,
                    tr(language, "body.output"),
                    cx,
                ));
            }
            if self.card.plugin_id.is_some() {
                body = body.child(
                    div()
                        .mt(px(4.0))
                        .mb(px(2.0))
                        .ml(px(4.0))
                        .text_size(px(11.0))
                        .line_height(px(16.0))
                        .text_color(p.alias_label_caption)
                        .child(tr(language, "panel.hint")),
                );
            }
            if let Some(inspect) = &self.on_inspect {
                let inspect = inspect.clone();
                body = body.child(
                    div()
                        .id("cordis-define-inspect")
                        .mt(px(4.0))
                        .ml(px(4.0))
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .px(px(8.0))
                        .py(px(2.0))
                        .border(px(0.5))
                        .border_color(p.alias_border_l4)
                        .rounded_full()
                        .bg(p.alias_bg_base)
                        .cursor_pointer()
                        .opacity(0.0)
                        .group_hover("cordis-card", |button| button.opacity(1.0))
                        .focus(|button| button.opacity(1.0))
                        .text_color(p.alias_label_secondary)
                        .hover(|style| {
                            style
                                .bg(p.alias_interactive_bg_hover_solid)
                                .text_color(p.alias_label_primary)
                        })
                        .on_click(move |_, _, _| inspect())
                        .child(icon("inspect-outline").size(14.0))
                        .child(tr(language, "action.inspect")),
                );
            }
            root = root.child(body);
        }
        root
    }
}

fn source_tab(
    id: String,
    label: SharedString,
    active: bool,
    available: bool,
    cx: &mut Context<CordisDefineRowView>,
    select: fn(&mut CordisDefineRowView),
) -> impl IntoElement {
    let p = cx.theme().palette;
    div()
        .id(SharedString::from(format!("cordis-source-{id}")))
        .px(px(10.0))
        .flex()
        .items_center()
        .text_size(px(13.0))
        .text_color(if active {
            p.alias_state_business_primary
        } else {
            p.alias_label_tertiary
        })
        .when(active, |tab| {
            tab.border_b(px(2.0))
                .border_color(p.alias_state_business_primary)
        })
        .when(!available, |tab| tab.opacity(0.4))
        .when(available, |tab| {
            tab.cursor_pointer()
                .hover(|style| {
                    style
                        .bg(p.alias_interactive_bg_hover)
                        .text_color(p.alias_label_primary)
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    select(this);
                    cx.notify();
                }))
        })
        .child(label)
}

fn output_block(output: &str, error: bool, label: SharedString, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    div()
        .id("cordis-define-output-scroll")
        .flex()
        .flex_col()
        .max_h(px(260.0))
        .overflow_y_scroll()
        .mt(px(4.0))
        .mb(px(4.0))
        .child(
            div()
                .py(px(2.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .line_height(px(16.0))
                .text_color(p.alias_label_caption)
                .child(label.to_string().to_uppercase()),
        )
        .child(
            div()
                .px(px(10.0))
                .py(px(8.0))
                .border(px(0.5))
                .border_color(p.alias_border_l1)
                .rounded(px(8.0))
                .bg(p.alias_markdown_code_block)
                .font_family(cx.theme().typography.code_family.clone())
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(if error {
                    p.alias_state_error_primary
                } else {
                    p.alias_label_secondary
                })
                .child(output.to_owned()),
        )
}

/// Native renderer seam for a Package-owned interactive business view.
pub type BusinessViewRenderer = Rc<dyn Fn() -> AnyElement>;

/// Native `cordis_run` card and host seat for Package-owned UI.
pub struct CordisRunRowView {
    pub card: CordisRunCard,
    pub reading: RunReading,
    pub call_id: String,
    pub language: CordisLanguage,
    pub failure_message: Option<String>,
    pub business_view: Option<BusinessViewRenderer>,
    pub on_inspect: Option<Rc<dyn Fn()>>,
}

impl CordisRunRowView {
    pub fn new(
        card: CordisRunCard,
        reading: RunReading,
        call_id: impl Into<String>,
        language: CordisLanguage,
    ) -> Self {
        Self {
            card,
            reading,
            call_id: call_id.into(),
            language,
            failure_message: None,
            business_view: None,
            on_inspect: None,
        }
    }

    /// Publish this successful result into the session-local ownership index.
    /// The card model is immutable, so one builder-time publication is the
    /// native equivalent of the React mount/update effect.
    pub fn observe_run_card(
        &self,
        observe: impl FnOnce(super::run_card_index::CordisRunCardPointer),
    ) {
        if let Some(pointer) = super::readings::run_card_pointer(&self.card, &self.call_id) {
            observe(pointer);
        }
    }
}

impl Render for CordisRunRowView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let language = self.language;
        let summary = self.card.error_summary.clone().unwrap_or_else(|| {
            self.card.plugin_id.as_ref().map_or_else(
                || self.call_id.clone(),
                |plugin| match &self.card.package_id {
                    Some(package) => format!("{plugin} · {package}"),
                    None => plugin.to_string(),
                },
            )
        });
        let title_key = if self.card.mode == Some(super::events::CordisDynamicRunMode::Update) {
            "row.updateTitle"
        } else {
            "row.runTitle"
        };
        let status_color = match self.reading {
            RunReading::AwaitingApproval | RunReading::ClientPending => p.alias_state_warn_label,
            RunReading::Running => p.alias_state_success_primary,
            RunReading::Failed => p.alias_state_error_primary,
            _ => p.alias_label_caption,
        };
        let mut root = div()
            .id(SharedString::from(format!("cordis-run-{}", self.call_id)))
            .group("cordis-card")
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_h(px(32.0))
                    .child(
                        div()
                            .flex_none()
                            .mr(px(8.0))
                            .text_color(p.alias_state_business_primary)
                            .child(icon("code-outline").size(14.0)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(p.alias_state_business_primary)
                            .text_size(px(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .line_height(px(24.0))
                            .child(tr(language, title_key)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(2.0))
                            .h(px(2.0))
                            .mx(px(8.0))
                            .rounded_full()
                            .bg(p.alias_state_business_primary),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(13.0))
                            .line_height(px(24.0))
                            .text_color(if self.card.error_summary.is_some() {
                                p.alias_state_error_primary
                            } else {
                                p.alias_label_secondary
                            })
                            .child(summary),
                    )
                    .child(
                        div()
                            .flex_none()
                            .ml(px(8.0))
                            .text_size(px(12.0))
                            .line_height(px(24.0))
                            .text_color(status_color)
                            .child(tr(language, self.reading.label_key())),
                    )
                    .when_some(self.on_inspect.clone(), |row, inspect| {
                        row.child(inspect_button(
                            "cordis-run-inspect",
                            tr(language, "action.inspect"),
                            inspect,
                            cx,
                        ))
                    }),
            );
        if self.reading == RunReading::Removed {
            root = root.child(message_box(tr(language, "run.removed").to_string(), cx));
        }
        if self.reading == RunReading::Superseded {
            root = root.child(message_box(tr(language, "run.superseded").to_string(), cx));
        }
        if self.reading == RunReading::Failed {
            if let Some(message) = &self.failure_message {
                root = root.child(message_box(message.clone(), cx));
            }
        }
        let show_business = self.reading == RunReading::Running
            && self.card.state == CordisToolState::Ok
            && self.card.plugin_id.is_some()
            && self.card.package_id.is_some()
            && self.card.plugin_run_id.is_some()
            && self.card.seq.is_some();
        if show_business {
            let mut business = div()
                .min_w_0()
                .overflow_hidden()
                .border(px(0.5))
                .border_color(p.alias_border_l4)
                .rounded(px(12.0))
                .bg(p.alias_bg_base);
            if let Some(renderer) = &self.business_view {
                business = business.child(renderer());
            } else if let Some(output) = &self.card.output {
                business = business.child(run_output(output, false, cx));
            }
            root = root.child(business);
        } else if self.reading != RunReading::Removed
            && self.reading != RunReading::Superseded
            && let Some(output) = &self.card.output
        {
            root = root.child(run_output(output, true, cx));
        }
        root
    }
}

fn inspect_button(
    id: &'static str,
    label: SharedString,
    inspect: Rc<dyn Fn()>,
    cx: &App,
) -> impl IntoElement {
    let p = cx.theme().palette;
    div()
        .id(id)
        .w(px(24.0))
        .h(px(24.0))
        .ml(px(4.0))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .opacity(0.0)
        .group_hover("cordis-card", |button| button.opacity(1.0))
        .focus(|button| button.opacity(1.0))
        .hover(|style| style.bg(p.alias_interactive_bg_hover))
        .child(icon("inspect-outline").size(14.0))
        .on_click(move |_, _, _| inspect())
        .tooltip(move |_, cx| cx.new(|_| CordisTooltip(label.clone())).into())
}

struct CordisTooltip(SharedString);

impl Render for CordisTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .rounded(px(8.0))
            .px(px(8.0))
            .py(px(4.0))
            .text_size(px(12.0))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .child(self.0.clone())
    }
}

fn message_box(message: String, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    div()
        .px(px(12.0))
        .py(px(8.0))
        .rounded(px(8.0))
        .bg(p.alias_button_ghost_active_fill)
        .text_color(p.alias_label_tertiary)
        .text_size(px(12.0))
        .line_height(px(18.0))
        .child(message)
}

fn run_output(output: &str, bordered: bool, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    div()
        .id("cordis-run-output-scroll")
        .px(px(12.0))
        .py(px(10.0))
        .overflow_y_scroll()
        .when(bordered, |output| {
            output
                .border(px(0.5))
                .border_color(p.alias_border_l4)
                .rounded(px(8.0))
        })
        .bg(p.alias_markdown_code_block)
        .font_family(cx.theme().typography.code_family.clone())
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(p.alias_label_secondary)
        .child(output.to_owned())
}

/// Native `cordis_stop` / `cordis_undefine` card.
pub struct CordisActionRowView {
    pub card: CordisActionCard,
    pub tool_name: String,
    pub call_id: String,
    pub language: CordisLanguage,
    pub on_inspect: Option<Rc<dyn Fn()>>,
}

impl Render for CordisActionRowView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let language = self.language;
        let remove = self.tool_name == "cordis_undefine";
        let summary = self
            .card
            .error_summary
            .clone()
            .or_else(|| self.card.plugin_id.as_ref().map(ToString::to_string))
            .unwrap_or_else(|| self.call_id.clone());
        let mut root = div()
            .id(SharedString::from(format!(
                "cordis-action-{}",
                self.call_id
            )))
            .group("cordis-card")
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_h(px(32.0))
                    .child(
                        div()
                            .flex_none()
                            .mr(px(8.0))
                            .text_color(p.alias_state_business_primary)
                            .child(
                                icon(if remove { "trash-outline" } else { "stop-fill" }).size(14.0),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(p.alias_state_business_primary)
                            .text_size(px(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .line_height(px(24.0))
                            .child(tr(
                                language,
                                if remove {
                                    "row.removeTitle"
                                } else {
                                    "row.stopTitle"
                                },
                            )),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(2.0))
                            .h(px(2.0))
                            .mx(px(8.0))
                            .rounded_full()
                            .bg(p.alias_state_business_primary),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(13.0))
                            .line_height(px(24.0))
                            .text_color(if self.card.error_summary.is_some() {
                                p.alias_state_error_primary
                            } else {
                                p.alias_label_secondary
                            })
                            .child(summary),
                    )
                    .when_some(self.on_inspect.clone(), |row, inspect| {
                        row.child(inspect_button(
                            "cordis-action-inspect",
                            tr(language, "action.inspect"),
                            inspect,
                            cx,
                        ))
                    }),
            );
        if let Some(output) = &self.card.output {
            root = root.child(run_output(output, true, cx));
        }
        root
    }
}

/// Argument-free preparation prefix shared by all Cordis cards.
pub struct CordisPreparingRowView {
    pub tool_name: String,
    pub title: String,
    pub icon: &'static str,
    pub language: CordisLanguage,
}

impl Render for CordisPreparingRowView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .flex()
            .items_center()
            .min_h(px(32.0))
            .child(
                div()
                    .w(px(0.0))
                    .h(px(0.0))
                    .overflow_hidden()
                    .opacity(0.0)
                    .child(tr(self.language, "a11y.preparing")),
            )
            .child(
                div()
                    .flex_none()
                    .mr(px(8.0))
                    .text_color(p.alias_state_business_primary)
                    .child(icon(self.icon).size(14.0)),
            )
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .line_height(px(24.0))
                    .text_color(p.alias_state_business_primary)
                    .child(self.title.clone()),
            )
    }
}

/// Frame-wide panel row action. The owner supplies a synchronous trigger that
/// can start the corresponding async lifecycle operation at the integration boundary.
#[derive(Clone)]
pub struct PanelAction {
    pub id: &'static str,
    pub label_key: &'static str,
    pub icon: &'static str,
    pub disabled: bool,
    pub trigger: Rc<dyn Fn()>,
}

/// Native frame-wide Cordis panel projection.
pub struct CordisPanelView {
    pub rows: Vec<RowView>,
    pub selected: HashMap<CordisDynamicPluginId, super::events::CordisDynamicPackageId>,
    pub statuses: HashMap<CordisDynamicPluginId, PanelStatus>,
    pub language: CordisLanguage,
    pub wide: bool,
    pub open: bool,
    pub running_count: usize,
    pub approval_count: usize,
    pub current_session: Option<super::events::SessionId>,
    pub loading: bool,
    pub read_error: Option<String>,
    pub actions: HashMap<CordisDynamicPluginId, Vec<PanelAction>>,
    pub failure_messages: HashMap<CordisDynamicPluginId, String>,
    pub render_failure_messages: HashMap<CordisDynamicPluginId, String>,
    pub action_errors: HashMap<CordisDynamicPluginId, String>,
    pub row_names: HashMap<CordisDynamicPluginId, String>,
    pub row_purposes: HashMap<CordisDynamicPluginId, String>,
    pub active_version_labels: HashMap<CordisDynamicPluginId, String>,
    pub busy_plugins: std::collections::BTreeSet<CordisDynamicPluginId>,
    pub on_select_version:
        Option<Rc<dyn Fn(CordisDynamicPluginId, super::events::CordisDynamicPackageId)>>,
    pub retry_requests: HashMap<CordisDynamicPluginId, super::events::CordisUserRunRequest>,
    pub rollback_requests: HashMap<CordisDynamicPluginId, super::events::CordisUserRunRequest>,
    pub on_panel_intent: Option<Rc<dyn Fn(PanelIntent)>>,
    pub on_refresh: Option<Rc<dyn Fn()>>,
    visible_approval_requests: std::collections::BTreeSet<super::events::ApprovalRequestId>,
    version_menu_open: std::collections::BTreeSet<CordisDynamicPluginId>,
}

impl CordisPanelView {
    pub fn new(language: CordisLanguage, wide: bool) -> Self {
        Self {
            rows: Vec::new(),
            selected: HashMap::new(),
            statuses: HashMap::new(),
            language,
            wide,
            open: false,
            running_count: 0,
            approval_count: 0,
            current_session: None,
            loading: false,
            read_error: None,
            actions: HashMap::new(),
            failure_messages: HashMap::new(),
            render_failure_messages: HashMap::new(),
            action_errors: HashMap::new(),
            row_names: HashMap::new(),
            row_purposes: HashMap::new(),
            active_version_labels: HashMap::new(),
            busy_plugins: std::collections::BTreeSet::new(),
            on_select_version: None,
            retry_requests: HashMap::new(),
            rollback_requests: HashMap::new(),
            on_panel_intent: None,
            on_refresh: None,
            visible_approval_requests: std::collections::BTreeSet::new(),
            version_menu_open: std::collections::BTreeSet::new(),
        }
    }

    /// Initial mount effect: read the inventory once even before the panel opens.
    pub fn start(&self) {
        if let Some(refresh) = &self.on_refresh {
            refresh();
        }
    }

    /// Record the currently visible approval requests. A newly discovered
    /// request opens the panel automatically, matching the React effect.
    pub fn note_approval_requests<I>(&mut self, request_ids: I, cx: &mut Context<Self>)
    where
        I: IntoIterator<Item = super::events::ApprovalRequestId>,
    {
        let now: std::collections::BTreeSet<_> = request_ids.into_iter().collect();
        let discovered = now
            .iter()
            .any(|request_id| !self.visible_approval_requests.contains(request_id));
        self.visible_approval_requests = now;
        if discovered {
            self.set_open(true, cx);
        }
    }

    /// Open or close and fire the owner refresh exactly when the panel opens.
    pub fn set_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.open == open {
            return;
        }
        self.open = open;
        if open && let Some(refresh) = &self.on_refresh {
            refresh();
        }
        cx.notify();
    }
}

impl Render for CordisPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let language = self.language;
        let count = interpolate(
            translate(language, "panel.runningCount"),
            &[("count", self.running_count)],
        );
        let mine: Vec<_> = self
            .rows
            .iter()
            .filter(|row| {
                self.current_session
                    .as_ref()
                    .is_some_and(|session| &row.agent_id == session)
            })
            .cloned()
            .collect();
        let theirs: Vec<_> = self
            .rows
            .iter()
            .filter(|row| {
                self.current_session
                    .as_ref()
                    .is_none_or(|session| &row.agent_id != session)
            })
            .cloned()
            .collect();
        let mut make_rows = |rows: &[RowView]| -> Vec<AnyElement> {
            rows.iter()
                .map(|row| {
                    panel_row(
                        row,
                        self.statuses.get(&row.plugin_id).copied(),
                        self.selected.get(&row.plugin_id),
                        language,
                        self.actions.get(&row.plugin_id),
                        self.failure_messages.get(&row.plugin_id),
                        self.render_failure_messages.get(&row.plugin_id),
                        self.action_errors.get(&row.plugin_id),
                        self.on_select_version.clone(),
                        self.retry_requests.get(&row.plugin_id),
                        self.rollback_requests.get(&row.plugin_id),
                        self.version_menu_open.contains(&row.plugin_id),
                        self.busy_plugins.contains(&row.plugin_id),
                        self.row_names.get(&row.plugin_id),
                        self.row_purposes.get(&row.plugin_id),
                        self.active_version_labels.get(&row.plugin_id),
                        self.on_panel_intent.clone(),
                        cx,
                    )
                    .into_any_element()
                })
                .collect()
        };
        let make_group = |title: SharedString, rows: Vec<AnyElement>| -> Option<AnyElement> {
            (!rows.is_empty()).then(|| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .line_height(px(16.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.alias_label_caption)
                            .child(title.to_string().to_uppercase()),
                    )
                    .child(div().flex().flex_col().gap(px(8.0)).children(rows))
                    .into_any_element()
            })
        };
        let current_group = make_group(tr(language, "panel.group.current"), make_rows(&mine));
        let other_group = make_group(tr(language, "panel.group.others"), make_rows(&theirs));
        let mut root = div()
            .id("cordis-panel-layer")
            .relative()
            .flex()
            .items_center()
            .when(self.wide, |layer| layer.w_full().h(px(42.0)).mt(px(8.0)))
            .when(!self.wide, |layer| layer.w(px(36.0)).h(px(36.0)))
            .when(self.rows.is_empty(), |layer| {
                layer.w(px(0.0)).h(px(0.0)).overflow_hidden().opacity(0.0)
            })
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if this.open {
                    this.set_open(false, cx);
                }
            }));
        if self.open {
            root = root.child(deferred(
                div()
                    .absolute()
                    .left(px(0.0))
                    .bottom(px(if self.wide { 50.0 } else { 44.0 }))
                    .w(px(420.0))
                    .max_h(window.viewport_size().height * 0.6)
                    .max_w(window.viewport_size().width - px(24.0))
                    .overflow_hidden()
                    .rounded(px(12.0))
                    .bg(p.specific_menu)
                    .shadow(cx.theme().elevation_prominent(p.alias_border_l1))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .min_h(px(44.0))
                            .px(px(12.0))
                            .py(px(10.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .line_height(px(20.0))
                            .text_color(p.alias_label_primary)
                            .child(tr(language, "panel.title")),
                    )
                    .child(
                        div()
                            .id("cordis-panel-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px(px(12.0))
                            .pb(px(12.0))
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .when_some(self.read_error.clone(), |body, error| {
                                body.child(
                                    div()
                                        .text_size(px(12.0))
                                        .line_height(px(18.0))
                                        .text_color(p.alias_state_error_primary)
                                        .child(interpolate(
                                            translate(language, "panel.readFailed"),
                                            &[("message", error)],
                                        )),
                                )
                            })
                            .when(self.loading && self.read_error.is_none(), |body| {
                                body.child(
                                    div()
                                        .text_size(px(12.0))
                                        .line_height(px(18.0))
                                        .text_color(p.alias_label_tertiary)
                                        .child(tr(language, "panel.loading")),
                                )
                            })
                            .when(!self.loading && self.rows.is_empty(), |body| {
                                body.child(
                                    div()
                                        .text_size(px(12.0))
                                        .line_height(px(18.0))
                                        .text_color(p.alias_label_tertiary)
                                        .child(tr(language, "panel.empty")),
                                )
                            })
                            .children(current_group)
                            .children(other_group),
                    ),
            ));
        }
        root.child(
            div()
                .id("cordis-panel-badge")
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(8.0))
                .when(self.wide, |badge| {
                    badge.w_full().h(px(42.0)).px(px(10.0)).rounded(px(12.0))
                })
                .when(!self.wide, |badge| {
                    badge
                        .w(px(36.0))
                        .h(px(36.0))
                        .justify_center()
                        .rounded_full()
                })
                .hover(|style| style.bg(p.alias_interactive_bg_hover))
                .when(self.approval_count > 0, |badge| {
                    badge.bg(p.alias_interactive_bg_hover)
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    let open = !this.open;
                    this.set_open(open, cx);
                }))
                .child(icon("cordis-plugin-outline").size(if self.wide { 16.0 } else { 18.0 }))
                .when(self.wide, |badge| {
                    badge
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(14.0))
                                .text_color(p.alias_label_primary)
                                .child(tr(language, "panel.trigger")),
                        )
                        .child(
                            div()
                                .flex_none()
                                .ml_auto()
                                .text_size(px(12.0))
                                .line_height(px(16.0))
                                .text_color(p.alias_label_tertiary)
                                .child(count),
                        )
                }),
        )
    }
}

fn panel_row(
    row: &RowView,
    status: Option<PanelStatus>,
    selected_id: Option<&super::events::CordisDynamicPackageId>,
    language: CordisLanguage,
    actions: Option<&Vec<PanelAction>>,
    failure_text: Option<&String>,
    render_failure_text: Option<&String>,
    action_error: Option<&String>,
    on_select_version: Option<
        Rc<dyn Fn(CordisDynamicPluginId, super::events::CordisDynamicPackageId)>,
    >,
    retry_request: Option<&super::events::CordisUserRunRequest>,
    rollback_request: Option<&super::events::CordisUserRunRequest>,
    version_menu_open: bool,
    busy: bool,
    projected_name: Option<&String>,
    projected_purpose: Option<&String>,
    active_version_label: Option<&String>,
    on_panel_intent: Option<Rc<dyn Fn(PanelIntent)>>,
    cx: &mut Context<CordisPanelView>,
) -> impl IntoElement {
    let p = cx.theme().palette;
    let status = status.unwrap_or(PanelStatus::Idle);
    let package = row.listed.as_ref().and_then(|listed| {
        selected_id
            .and_then(|selected| {
                listed
                    .packages
                    .iter()
                    .find(|package| &package.package_id == selected)
            })
            .or_else(|| {
                listed.next_package_id.as_ref().and_then(|id| {
                    listed
                        .packages
                        .iter()
                        .find(|package| &package.package_id == id)
                })
            })
            .or_else(|| {
                listed.current_package_id.as_ref().and_then(|id| {
                    listed
                        .packages
                        .iter()
                        .find(|package| &package.package_id == id)
                })
            })
            .or_else(|| listed.packages.last())
    });
    let awaiting_activity = row
        .activity
        .as_ref()
        .filter(|activity| activity.is_awaiting_approval());
    let name = package.map_or_else(
        || {
            projected_name.cloned().unwrap_or_else(|| {
                awaiting_activity
                    .and_then(|activity| match activity {
                        super::events::CordisRunActivity::AwaitingApproval { name, .. } => {
                            Some(name.clone())
                        }
                        super::events::CordisRunActivity::Orchestrating { .. } => None,
                    })
                    .unwrap_or_else(|| row.plugin_id.to_string())
            })
        },
        |package| package.name.clone(),
    );
    let purpose = package.map_or_else(
        || {
            projected_purpose.cloned().unwrap_or_else(|| {
                awaiting_activity
                    .and_then(|activity| match activity {
                        super::events::CordisRunActivity::AwaitingApproval { purpose, .. } => {
                            Some(purpose.clone())
                        }
                        super::events::CordisRunActivity::Orchestrating { .. } => None,
                    })
                    .unwrap_or_default()
            })
        },
        |package| package.purpose.clone(),
    );
    let dot_color = match panel_dot_state(status, busy) {
        super::panel::StateDotState::Idle => p.alias_label_caption,
        super::panel::StateDotState::Ongoing => p.alias_state_warn_primary,
        super::panel::StateDotState::Done => p.alias_state_success_primary,
        super::panel::StateDotState::Warning => p.alias_state_warn_label,
        super::panel::StateDotState::Error => p.alias_state_error_primary,
    };
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .px(px(12.0))
        .pt(px(14.0))
        .pb(px(10.0))
        .border(px(0.5))
        .border_color(if status == PanelStatus::AwaitingApproval {
            p.alias_state_business_primary
        } else {
            p.alias_border_l4
        })
        .rounded(px(12.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_none()
                        .font_family(cx.theme().typography.code_family.clone())
                        .text_size(px(11.0))
                        .line_height(px(20.0))
                        .text_color(p.alias_label_tertiary)
                        .child(row.plugin_id.to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .line_height(px(20.0))
                        .text_color(p.alias_label_primary)
                        .child(name),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .h(px(20.0))
                        .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(dot_color))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .line_height(px(20.0))
                                .text_color(p.alias_label_caption)
                                .child(tr(language, status.label_key())),
                        ),
                ),
        )
        .when_some(
            row.listed
                .as_ref()
                .and_then(|listed| (listed.packages.len() > 1).then(|| listed.packages.clone())),
            |card, packages| {
                let selected_index = package.and_then(|selected| {
                    packages
                        .iter()
                        .position(|version| version.package_id == selected.package_id)
                });
                let shown_index = selected_index.unwrap_or(0);
                let shown = packages[shown_index].clone();
                let toggle_plugin = row.plugin_id.clone();
                let mut picker = div().flex().flex_col().gap(px(4.0)).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(11.0))
                                .line_height(px(18.0))
                                .text_color(p.alias_label_caption)
                                .child(tr(language, "panel.version")),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "cordis-version-{}",
                                    row.plugin_id
                                )))
                                .flex_1()
                                .min_w_0()
                                .h(px(26.0))
                                .px(px(8.0))
                                .border(px(0.5))
                                .border_color(p.alias_border_l3)
                                .rounded(px(7.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(11.0))
                                .line_height(px(25.0))
                                .text_color(p.alias_label_secondary)
                                .when(busy, |select| select.opacity(0.4))
                                .when(!busy, |select| {
                                    select.cursor_pointer().on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            if !this.version_menu_open.remove(&toggle_plugin) {
                                                this.version_menu_open
                                                    .insert(toggle_plugin.clone());
                                            }
                                            cx.notify();
                                        },
                                    ))
                                })
                                .child(format!("{} · {}", shown.name, shown.package_id)),
                        ),
                );
                if version_menu_open {
                    picker = picker.child(
                        div()
                            .ml(px(50.0))
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .rounded(px(7.0))
                            .border(px(0.5))
                            .border_color(p.alias_border_l3)
                            .bg(p.specific_menu)
                            .children(packages.into_iter().map(|version| {
                                let selected = package.is_some_and(|selected| {
                                    selected.package_id == version.package_id
                                });
                                let plugin = row.plugin_id.clone();
                                let package_id = version.package_id.clone();
                                let callback = on_select_version.clone();
                                let mut option = div()
                                    .id(SharedString::from(format!(
                                        "cordis-version-{}-{}",
                                        plugin, package_id
                                    )))
                                    .h(px(26.0))
                                    .px(px(8.0))
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.0))
                                    .text_color(if selected {
                                        p.alias_label_primary
                                    } else {
                                        p.alias_label_secondary
                                    })
                                    .bg(if selected {
                                        p.alias_interactive_bg_active
                                    } else {
                                        p.specific_menu
                                    })
                                    .cursor_pointer()
                                    .hover(|style| style.bg(p.alias_interactive_bg_hover))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.selected.insert(plugin.clone(), package_id.clone());
                                        this.version_menu_open.remove(&plugin);
                                        if let Some(callback) = &callback {
                                            callback(plugin.clone(), package_id.clone());
                                        }
                                        cx.notify();
                                    }));
                                if selected {
                                    option = option.child(icon("check-outline").size(11.0));
                                }
                                option.child(format!("{} · {}", version.name, version.package_id))
                            })),
                    );
                }
                card.child(picker)
            },
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .min_h(px(28.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(p.alias_label_tertiary)
                        .child(purpose),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .children(actions.into_iter().flatten().map(|action| {
                            let trigger = action.trigger.clone();
                            let button = div()
                                .id(SharedString::from(format!(
                                    "cordis-panel-{}-{}",
                                    row.plugin_id, action.id
                                )))
                                .w(px(28.0))
                                .h(px(28.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .text_color(p.alias_label_tertiary)
                                .tooltip({
                                    let label = tr(language, action.label_key);
                                    move |_, cx| cx.new(|_| CordisTooltip(label.clone())).into()
                                })
                                .when(!action.disabled, |button| {
                                    button
                                        .cursor_pointer()
                                        .hover(|style| {
                                            style
                                                .bg(p.alias_interactive_bg_hover)
                                                .text_color(p.alias_label_secondary)
                                        })
                                        .on_click(move |_, _, _| trigger())
                                })
                                .when(action.disabled, |button| button.opacity(0.4));
                            if action.id == "approve-plugin" {
                                button.child(
                                    div()
                                        .relative()
                                        .w(px(17.0))
                                        .h(px(14.0))
                                        .child(
                                            div()
                                                .absolute()
                                                .left(px(0.0))
                                                .top(px(1.0))
                                                .opacity(0.7)
                                                .child(icon("check-outline").size(12.0)),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .left(px(5.0))
                                                .top(px(1.0))
                                                .child(icon("check-outline").size(12.0)),
                                        ),
                                )
                            } else {
                                button.child(icon(action.icon).size(14.0))
                            }
                        })),
                ),
        )
        .when_some(
            row.listed.as_ref().and_then(|listed| {
                let next = listed.next_package_id.as_ref()?;
                (Some(next) != listed.current_package_id.as_ref()).then(|| {
                    (
                        listed
                            .current_package_id
                            .as_ref()
                            .map_or_else(String::new, |current| {
                                interpolate(
                                    translate(language, "panel.current"),
                                    &[("packageId", current.clone())],
                                )
                            }),
                        interpolate(
                            translate(language, "panel.next"),
                            &[("packageId", next.clone())],
                        ),
                    )
                })
            }),
            |card, (current, next)| {
                let retry_trigger = on_panel_intent
                    .clone()
                    .zip(retry_request.cloned())
                    .map(|(invoke, request)| {
                        Rc::new(move || {
                            invoke(PanelIntent::Run {
                                plugin_id: request.plugin_id.clone(),
                                request: request.clone(),
                            })
                        }) as Rc<dyn Fn()>
                    })
                    .filter(|_| !busy);
                let rollback_trigger = on_panel_intent
                    .clone()
                    .zip(rollback_request.cloned())
                    .map(|(invoke, request)| {
                        Rc::new(move || {
                            invoke(PanelIntent::Run {
                                plugin_id: request.plugin_id.clone(),
                                request: request.clone(),
                            })
                        }) as Rc<dyn Fn()>
                    })
                    .filter(|_| !busy);
                card.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .line_height(px(18.0))
                                .text_color(p.alias_label_caption)
                                .child(current),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .line_height(px(18.0))
                                .text_color(p.alias_label_caption)
                                .child(next),
                        )
                        .child(
                            div()
                                .ml_auto()
                                .flex()
                                .gap(px(6.0))
                                .child(panel_text_button(
                                    format!("cordis-retry-{}", row.plugin_id),
                                    tr(language, "action.retry"),
                                    retry_trigger,
                                    cx,
                                ))
                                .when_some(rollback_trigger, |buttons, trigger| {
                                    buttons.child(panel_text_button(
                                        format!("cordis-rollback-{}", row.plugin_id),
                                        tr(language, "action.rollback"),
                                        Some(trigger),
                                        cx,
                                    ))
                                }),
                        ),
                )
            },
        )
        .when_some(failure_text.cloned(), |card, message| {
            card.child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_state_error_primary)
                    .child(message),
            )
        })
        .when_some(action_error.cloned(), |card, message| {
            card.child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_state_error_primary)
                    .child(message),
            )
        })
        .when_some(render_failure_text.cloned(), |card, message| {
            card.child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_state_error_primary)
                    .child(message),
            )
        })
        .when_some(active_version_label.cloned(), |card, text| {
            card.child(
                div()
                    .text_size(px(11.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_label_caption)
                    .child(text),
            )
        })
}

/// Historical inventory lookup helper used by card adapters.
pub fn find_inventory_row<'a>(
    rows: &'a [DynamicCordisInventoryRow],
    plugin_id: &CordisDynamicPluginId,
) -> Option<&'a DynamicCordisInventoryRow> {
    rows.iter().find(|row| &row.plugin_id == plugin_id)
}

fn panel_text_button(
    id: String,
    label: SharedString,
    trigger: Option<Rc<dyn Fn()>>,
    cx: &App,
) -> impl IntoElement {
    let p = cx.theme().palette;
    let disabled = trigger.is_none();
    div()
        .id(SharedString::from(id))
        .px(px(8.0))
        .h(px(22.0))
        .rounded_full()
        .text_size(px(11.0))
        .line_height(px(22.0))
        .text_color(p.alias_label_secondary)
        .border(px(0.5))
        .border_color(p.alias_border_l3)
        .when(disabled, |button| button.opacity(0.4))
        .when_some(trigger, |button, trigger| {
            button
                .cursor_pointer()
                .hover(|style| style.bg(p.alias_interactive_bg_hover))
                .on_click(move |_, _, _| trigger())
        })
        .child(label)
}

/// Semantic lifecycle intent emitted by one panel control. This keeps exact
/// action/request derivation in the unit while leaving async execution to the
/// integration owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PanelIntent {
    Approve {
        plugin_id: CordisDynamicPluginId,
        request_id: super::events::ApprovalRequestId,
        approve_future_versions: bool,
    },
    Decline {
        plugin_id: CordisDynamicPluginId,
        request_id: super::events::ApprovalRequestId,
    },
    Run {
        plugin_id: CordisDynamicPluginId,
        request: super::events::CordisUserRunRequest,
    },
    Stop {
        plugin_id: CordisDynamicPluginId,
        session_id: super::events::SessionId,
    },
    Remove {
        plugin_id: CordisDynamicPluginId,
        session_id: super::events::SessionId,
    },
}

/// Convert the platform-neutral row action list into clickable GPUI actions.
pub fn panel_actions_for_model(
    model: &super::panel::PanelRowModel,
    invoke: Rc<dyn Fn(PanelIntent)>,
) -> Vec<PanelAction> {
    model
        .actions
        .iter()
        .copied()
        .filter_map(|kind| {
            let intent = match kind {
                super::panel::PanelActionKind::ApproveOnce => {
                    model.awaiting.as_ref().map(|id| PanelIntent::Approve {
                        plugin_id: model.plugin_id.clone(),
                        request_id: id.clone(),
                        approve_future_versions: false,
                    })
                }
                super::panel::PanelActionKind::ApprovePlugin => {
                    model.awaiting.as_ref().map(|id| PanelIntent::Approve {
                        plugin_id: model.plugin_id.clone(),
                        request_id: id.clone(),
                        approve_future_versions: true,
                    })
                }
                super::panel::PanelActionKind::Decline => {
                    model.awaiting.as_ref().map(|id| PanelIntent::Decline {
                        plugin_id: model.plugin_id.clone(),
                        request_id: id.clone(),
                    })
                }
                super::panel::PanelActionKind::RunSelected => {
                    let selected = model.selected_package.as_ref()?;
                    Some(PanelIntent::Run {
                        plugin_id: model.plugin_id.clone(),
                        request: super::events::CordisUserRunRequest {
                            agent_id: model.agent_id.clone(),
                            plugin_id: model.plugin_id.clone(),
                            package_id: selected.package_id.clone(),
                            mode: model
                                .run_mode
                                .unwrap_or(super::events::CordisDynamicRunMode::Run),
                            has_client_half: selected.has_client_half,
                        },
                    })
                }
                super::panel::PanelActionKind::RunActiveClient => {
                    let active = model.active_package.as_ref()?;
                    Some(PanelIntent::Run {
                        plugin_id: model.plugin_id.clone(),
                        request: super::events::CordisUserRunRequest {
                            agent_id: model.agent_id.clone(),
                            plugin_id: model.plugin_id.clone(),
                            package_id: active.package_id.clone(),
                            mode: super::events::CordisDynamicRunMode::Run,
                            has_client_half: true,
                        },
                    })
                }
                super::panel::PanelActionKind::Stop => Some(PanelIntent::Stop {
                    plugin_id: model.plugin_id.clone(),
                    session_id: model.agent_id.clone(),
                }),
                super::panel::PanelActionKind::Remove => Some(PanelIntent::Remove {
                    plugin_id: model.plugin_id.clone(),
                    session_id: model.agent_id.clone(),
                }),
            }?;
            let invoke = invoke.clone();
            Some(PanelAction {
                id: match kind {
                    super::panel::PanelActionKind::ApproveOnce => "approve-once",
                    super::panel::PanelActionKind::ApprovePlugin => "approve-plugin",
                    super::panel::PanelActionKind::Decline => "decline",
                    super::panel::PanelActionKind::RunSelected => "run-selected",
                    super::panel::PanelActionKind::RunActiveClient => "run-active-client",
                    super::panel::PanelActionKind::Stop => "stop",
                    super::panel::PanelActionKind::Remove => "remove",
                },
                label_key: kind.label_key(),
                icon: kind.icon(),
                disabled: model.busy,
                trigger: Rc::new(move || invoke(intent.clone())),
            })
        })
        .collect()
}

/// Populate the native panel from already ordered row views and their exact
/// platform-neutral projections. This is the integration adapter corresponding
/// to React's page-local `useState` values plus slot callbacks.
pub fn configure_panel_view(
    view: &mut CordisPanelView,
    rows: Vec<RowView>,
    models: &[super::panel::PanelRowModel],
    invoke: Rc<dyn Fn(PanelIntent)>,
    cx: &mut Context<CordisPanelView>,
) {
    view.note_approval_requests(models.iter().filter_map(|model| model.awaiting.clone()), cx);
    view.rows = super::panel::blocking_first(&rows);
    view.statuses.clear();
    view.actions.clear();
    view.failure_messages.clear();
    view.render_failure_messages.clear();
    view.action_errors.clear();
    view.row_names.clear();
    view.row_purposes.clear();
    view.active_version_labels.clear();
    view.busy_plugins.clear();
    view.retry_requests.clear();
    view.rollback_requests.clear();
    view.on_panel_intent = Some(invoke.clone());
    view.running_count = models
        .iter()
        .filter(|model| model.status == PanelStatus::Running)
        .count();
    view.approval_count = models
        .iter()
        .filter(|model| model.awaiting.is_some())
        .count();
    for model in models {
        view.statuses.insert(model.plugin_id.clone(), model.status);
        view.actions.insert(
            model.plugin_id.clone(),
            panel_actions_for_model(model, invoke.clone()),
        );
        if let Some(failure) = &model.failure_text {
            view.failure_messages
                .insert(model.plugin_id.clone(), failure.clone());
        }
        if let Some(failure) = &model.render_failure_text {
            view.render_failure_messages
                .insert(model.plugin_id.clone(), failure.clone());
        }
        if let Some(error) = &model.action_error {
            view.action_errors
                .insert(model.plugin_id.clone(), error.clone());
        }
        if model.busy {
            view.busy_plugins.insert(model.plugin_id.clone());
        }
        view.row_names
            .insert(model.plugin_id.clone(), model.name.clone());
        view.row_purposes
            .insert(model.plugin_id.clone(), model.purpose.clone());
        if let Some(label) = &model.active_version_label {
            view.active_version_labels
                .insert(model.plugin_id.clone(), label.clone());
        }
        if let Some(request) = model.retry_request() {
            view.retry_requests.insert(model.plugin_id.clone(), request);
        }
        if let Some(request) = model.rollback_request() {
            view.rollback_requests
                .insert(model.plugin_id.clone(), request);
        }
    }
}

/// Build the read-only Define row exactly from its injected face and frozen
/// tool block. Reactive snapshots are sampled by the caller at render
/// invalidation boundaries.
pub fn define_row_view_from_face(
    face: &super::slots::CordisCardFace,
    block: &super::card_model::ToolCallBlock,
    call_id: impl Into<String>,
    language: CordisLanguage,
) -> CordisDefineRowView {
    let card = super::card_model::cordis_define_card(block);
    let inventory = face.hooks.inventory.snapshot();
    let loaded = face.hooks.loaded.snapshot();
    let reading = super::readings::define_card_reading(&card, &inventory, &loaded);
    CordisDefineRowView::new(card, reading, call_id, language)
}

/// Build the Run row, publish its ownership pointer, derive supersession and
/// failure state, and attach the already-resolved native business-view slot.
pub fn run_row_view_from_face(
    face: &super::slots::CordisRunCardFace,
    block: &super::card_model::ToolCallBlock,
    call_id: impl Into<String>,
    language: CordisLanguage,
    business_view: Option<BusinessViewRenderer>,
) -> CordisRunRowView {
    let call_id = call_id.into();
    let card = super::card_model::cordis_run_card(block);
    if let Some(pointer) = super::readings::run_card_pointer(&card, &call_id) {
        (face.on_observe_run_card)(pointer);
    }
    let inventory = face.hooks.inventory.snapshot();
    let loaded = face.hooks.loaded.snapshot();
    let latest = face.hooks.run_cards.snapshot();
    let active_runs = face
        .hooks
        .active_runs
        .snapshot()
        .iter()
        .cloned()
        .collect::<HashMap<_, _>>();
    let reading = super::readings::run_card_reading(
        &card,
        &call_id,
        &inventory,
        &loaded,
        &latest,
        &active_runs,
    );
    let mut view = CordisRunRowView::new(card.clone(), reading, call_id, language);
    view.failure_message = super::readings::run_attempt_failure_message(&card, &inventory);
    view.business_view = business_view;
    view
}

/// Build one Stop/Remove row from its frozen block.
pub fn action_row_view(
    block: &super::card_model::ToolCallBlock,
    tool_name: impl Into<String>,
    call_id: impl Into<String>,
    language: CordisLanguage,
) -> CordisActionRowView {
    CordisActionRowView {
        card: super::card_model::cordis_action_card(block),
        tool_name: tool_name.into(),
        call_id: call_id.into(),
        language,
        on_inspect: None,
    }
}
