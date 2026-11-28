use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::{Rc, Weak},
};

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale,
    components::truncated,
    gpui::{
        AnyElement, App, Context, Div, EventEmitter, FontWeight, IntoElement, Render, Stateful,
        Window, div, prelude::*, px,
    },
    icon,
};

use super::{Dismiss, Fallback, Notice, Proposal, Reply, copy::message};

pub type Act<P> = Rc<dyn Fn(&str, Option<P>, &mut Window, &mut App)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Dismissed,
    Other,
}

pub type Body<T, P> =
    Rc<dyn Fn(&Proposal<T>, Option<Decision>, AnyElement, Act<P>, &App) -> Option<AnyElement>>;

pub struct BodyRegistration<T, P> {
    registry: Weak<RefCell<BTreeMap<String, Body<T, P>>>>,
    id: String,
}

impl<T, P> Drop for BodyRegistration<T, P> {
    fn drop(&mut self) {
        if let Some(registry) = self.registry.upgrade() {
            registry.borrow_mut().remove(&self.id);
        }
    }
}

pub struct Bodies<T, P>(Rc<RefCell<BTreeMap<String, Body<T, P>>>>);

impl<T, P> Clone for Bodies<T, P> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T, P> Default for Bodies<T, P> {
    fn default() -> Self {
        Self(Rc::default())
    }
}

impl<T, P> Bodies<T, P> {
    pub fn register(&self, id: String, body: Body<T, P>) -> Option<BodyRegistration<T, P>> {
        let mut entries = self.0.borrow_mut();
        if entries.contains_key(&id) {
            return None;
        }
        entries.insert(id.clone(), body);
        Some(BodyRegistration {
            registry: Rc::downgrade(&self.0),
            id,
        })
    }

    fn get(&self, id: &str) -> Option<Body<T, P>> {
        self.0.borrow().get(id).cloned()
    }
}

pub fn folded_preview(text: &str) -> Option<String> {
    let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut width = 0;
    for (index, ch) in compact.char_indices() {
        width += if matches!(ch,
            '\u{1100}'..='\u{11ff}' | '\u{2e80}'..='\u{2fdf}' | '\u{3000}'..='\u{30ff}' |
            '\u{31f0}'..='\u{31ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' |
            '\u{a960}'..='\u{a97f}' | '\u{ac00}'..='\u{d7ff}' | '\u{f900}'..='\u{faff}' |
            '\u{ff00}'..='\u{ff60}' | '\u{ffe0}'..='\u{ffe6}' | '\u{20000}'..='\u{323af}'
        ) {
            2
        } else {
            1
        };
        if width > 260 {
            return Some(format!("{}…", compact[..index].trim_end()));
        }
    }
    None
}

pub struct ActionCard<T, P> {
    proposal: Option<Proposal<T>>,
    decision: Option<Decision>,
    fallback: Fallback,
    bodies: Bodies<T, P>,
    act: Act<P>,
    expanded: bool,
    locale: Locale,
}

impl<T: 'static, P: 'static> EventEmitter<Dismiss> for ActionCard<T, P> {}

impl<T: 'static, P: 'static> ActionCard<T, P> {
    pub fn new(bodies: Bodies<T, P>, act: Act<P>, locale: Locale) -> Self {
        Self {
            proposal: None,
            decision: None,
            fallback: Fallback::default(),
            bodies,
            act,
            expanded: false,
            locale,
        }
    }

    pub fn project(
        &mut self,
        proposal: Option<Proposal<T>>,
        decision: Option<Decision>,
        locale: Locale,
        cx: &mut Context<Self>,
    ) {
        if self
            .proposal
            .as_ref()
            .map(|proposal| (&proposal.id, &proposal.brief))
            != proposal
                .as_ref()
                .map(|proposal| (&proposal.id, &proposal.brief))
        {
            self.expanded = false;
        }
        self.fallback.project(
            proposal.as_ref().map(|proposal| proposal.id.as_str()),
            decision.is_some(),
        );
        self.proposal = proposal;
        self.decision = decision;
        self.locale = locale;
        cx.notify();
    }

    pub fn settle(&mut self, request: Dismiss, reply: Reply, cx: &mut Context<Self>) {
        if self.fallback.settle(request, reply) {
            cx.notify();
        }
    }

    fn summary(&self, proposal: &Proposal<T>, cx: &Context<Self>) -> Div {
        let p = cx.theme().palette;
        let preview = folded_preview(&proposal.brief);
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .text_size(px(16.))
                    .line_height(px(24.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(proposal.title.clone()),
            )
            .child(
                div()
                    .mt(px(8.))
                    .text_size(px(13.))
                    .line_height(px(22.1))
                    .text_color(p.alias_label_secondary)
                    .child(if self.expanded {
                        proposal.brief.clone()
                    } else {
                        preview.clone().unwrap_or_else(|| proposal.brief.clone())
                    }),
            )
            .when(preview.is_some(), |summary| {
                summary.child(
                    action(
                        "toggle-brief",
                        message(
                            self.locale,
                            if self.expanded {
                                "collapseBrief"
                            } else {
                                "expandBrief"
                            },
                        ),
                        false,
                        cx,
                    )
                    .mt(px(8.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.expanded = !this.expanded;
                        cx.notify();
                    })),
                )
            })
    }
}

fn action(id: &'static str, label: &'static str, disabled: bool, cx: &App) -> Stateful<Div> {
    let p = cx.theme().palette;
    let button = div()
        .id(id)
        .flex()
        .items_center()
        .px(px(8.))
        .min_h(px(24.))
        .rounded(px(8.))
        .text_size(px(12.))
        .child(label);
    if disabled {
        return button.opacity(0.45);
    }
    button
        .focusable()
        .tab_index(0)
        .cursor_pointer()
        .focus_ring_inset(cx)
        .hover(move |style| style.bg(p.alias_interactive_bg_hover))
        .active(move |style| style.bg(p.alias_interactive_bg_active))
}

impl<T: 'static, P: 'static> Render for ActionCard<T, P> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(proposal) = &self.proposal else {
            return div();
        };
        let p = cx.theme().palette;
        let card = div()
            .my(px(16.))
            .rounded(px(12.))
            .overflow_hidden()
            .bg(p.alias_bg_layer_1)
            .border(px(0.5))
            .border_color(p.alias_border_l2)
            .text_color(p.alias_label_primary);
        if let Some(body) = self.bodies.get(&proposal.action)
            && let Some(rendered) = body(
                proposal,
                self.decision,
                self.summary(proposal, cx).into_any_element(),
                self.act.clone(),
                cx,
            )
        {
            return card.child(rendered);
        }
        let status = self
            .fallback
            .notice()
            .map(|notice| match notice {
                Notice::Unavailable => "unavailable",
                Notice::Transport => "transport",
            })
            .or((self.decision == Some(Decision::Dismissed)).then_some("dismissed"));
        card.child(
            div()
                .px(px(20.))
                .pt(px(12.))
                .pb(px(20.))
                .child(self.summary(proposal, cx))
                .children(status.map(|key| {
                    div()
                        .mt(px(12.))
                        .text_size(px(12.))
                        .line_height(px(19.2))
                        .text_color(p.alias_label_secondary)
                        .child(message(self.locale, key))
                }))
                .when(self.decision.is_none(), |body| {
                    let enabled = self.fallback.can_dismiss();
                    let button = action(
                        "action-card-dismiss",
                        message(self.locale, "dismiss"),
                        !enabled,
                        cx,
                    )
                    .when(enabled, |button| {
                        button.on_click(cx.listener(|this, _, _, cx| {
                            if let Some(dismiss) = this.fallback.begin() {
                                cx.emit(dismiss);
                                cx.notify();
                            }
                        }))
                    });
                    body.child(div().mt(px(12.)).flex().justify_end().child(button))
                }),
        )
    }
}

pub struct SettingsRow {
    pub enabled: bool,
    pub writable: bool,
    pub failed: bool,
    pub locale: Locale,
    details: bool,
}

impl EventEmitter<bool> for SettingsRow {}

impl SettingsRow {
    pub fn new(locale: Locale) -> Self {
        Self {
            enabled: false,
            writable: false,
            failed: false,
            locale,
            details: false,
        }
    }
}

impl Render for SettingsRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let text = |key| message(self.locale, key);
        let toggle = div()
            .id("recommendation-settings-toggle")
            .w(px(36.))
            .h(px(20.))
            .flex()
            .items_center()
            .p(px(2.))
            .rounded_full()
            .justify_between()
            .bg(if self.enabled {
                p.alias_state_business_primary
            } else {
                p.alias_interactive_bg_active
            })
            .when(self.enabled, |row| row.child(div().flex_1()))
            .child(
                div()
                    .flex_none()
                    .size(px(16.))
                    .rounded_full()
                    .bg(p.alias_label_on_color),
            )
            .when(self.writable, |toggle| {
                toggle
                    .focusable()
                    .tab_index(0)
                    .cursor_pointer()
                    .focus_ring_inset(cx)
                    .hover(|row| row.opacity(0.8))
                    .active(|row| row.opacity(0.7))
                    .on_click(cx.listener(|this, _, _, cx| cx.emit(!this.enabled)))
            })
            .when(!self.writable, |toggle| toggle.opacity(0.45));
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .py(px(16.))
            .border_b(px(0.5))
            .border_color(p.alias_border_l2)
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        truncated(text("settings.title"))
                            .text_size(px(14.))
                            .text_color(p.alias_label_primary),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                truncated(text("settings.description"))
                                    .text_size(px(12.))
                                    .text_color(p.alias_label_tertiary),
                            )
                            .child(
                                action("recommendation-settings-details", "", false, cx)
                                    .child(icon("info-outline").size(14.))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.details = !this.details;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(self.details, |row| {
                        row.child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.alias_label_secondary)
                                .child(text("settings.details")),
                        )
                    })
                    .when(self.failed, |row| {
                        row.child(
                            div()
                                .text_size(px(12.))
                                .text_color(p.alias_state_error_primary)
                                .child(text("settings.error")),
                        )
                    }),
            )
            .child(toggle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_registration_reserves_a_kind_only_until_disposal() {
        let bodies: Bodies<(), ()> = Bodies::default();
        let body: Body<(), ()> = Rc::new(|_, _, _, _, _| None);
        let registration = bodies.register("creator".into(), body.clone()).unwrap();
        assert!(bodies.get("creator").is_some());
        assert!(bodies.register("creator".into(), body.clone()).is_none());
        drop(registration);
        assert!(bodies.get("creator").is_none());
        assert!(bodies.register("creator".into(), body).is_some());
    }

    #[test]
    fn folded_preview_counts_cjk_as_two_cells() {
        assert_eq!(folded_preview(&"字".repeat(130)), None);
        assert_eq!(
            folded_preview(&"字".repeat(131)),
            Some(format!("{}…", "字".repeat(130)))
        );
    }
}
