use std::{rc::Rc, time::Duration};

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale,
    composer::{Draft, Motion},
    gpui::{
        App, Context, Div, ElementId, EventEmitter, FocusHandle, FontWeight, IntoElement,
        KeyDownEvent, Render, Stateful, Subscription as GpuiSubscription, Timer, Window, div,
        prelude::*, px,
    },
    icon,
    metrics::radius,
};

use super::{
    Act, ActionCardId, ActionCardProposal, Bodies, Decision, Dismiss, Fallback, Notice, Reply,
    SessionAct, SettingsForm, SettingsReply, SettingsStatus, SettingsWrite, SettingsWriter,
    copy::message,
    fallback_reply,
    registry::{BodyFrame, FoldedTextProps},
    settings_reply,
};

const FOLD_WIDTH: usize = 260;
const TOOLTIP_DELAY: Duration = Duration::from_millis(300);

fn in_ranges(ch: char, ranges: &[(u32, u32)]) -> bool {
    let value = ch as u32;
    ranges
        .iter()
        .any(|(start, end)| *start <= value && value <= *end)
}

const HAN: &[(u32, u32)] = &[
    (0x2e80, 0x2e99),
    (0x2e9b, 0x2ef3),
    (0x2f00, 0x2fd5),
    (0x3005, 0x3005),
    (0x3007, 0x3007),
    (0x3021, 0x3029),
    (0x3038, 0x303a),
    (0x303b, 0x303b),
    (0x3400, 0x4dbf),
    (0x4e00, 0x9fff),
    (0xf900, 0xfa6d),
    (0xfa70, 0xfad9),
    (0x16fe2, 0x16fe2),
    (0x16fe3, 0x16fe3),
    (0x16ff0, 0x16ff1),
    (0x16ff2, 0x16ff3),
    (0x16ff4, 0x16ff6),
    (0x20000, 0x2a6df),
    (0x2a700, 0x2b81e),
    (0x2b820, 0x2cead),
    (0x2ceb0, 0x2ebe0),
    (0x2ebf0, 0x2ee5d),
    (0x2f800, 0x2fa1d),
    (0x30000, 0x3134a),
    (0x31350, 0x33479),
];
const HIRAGANA: &[(u32, u32)] = &[
    (0x3041, 0x3096),
    (0x309d, 0x309e),
    (0x309f, 0x309f),
    (0x1b001, 0x1b11f),
    (0x1b123, 0x1b123),
    (0x1b132, 0x1b132),
    (0x1b150, 0x1b152),
    (0x1f200, 0x1f200),
];
const KATAKANA: &[(u32, u32)] = &[
    (0x30a1, 0x30fa),
    (0x30fd, 0x30fe),
    (0x30ff, 0x30ff),
    (0x31f0, 0x31ff),
    (0x32d0, 0x32fe),
    (0x3300, 0x3357),
    (0xff66, 0xff6f),
    (0xff71, 0xff9d),
    (0x1aff0, 0x1aff3),
    (0x1aff5, 0x1affb),
    (0x1affd, 0x1affe),
    (0x1b000, 0x1b000),
    (0x1b120, 0x1b122),
    (0x1b124, 0x1b128),
    (0x1b155, 0x1b155),
    (0x1b164, 0x1b168),
];
const HANGUL: &[(u32, u32)] = &[
    (0x1100, 0x11ff),
    (0x302e, 0x302f),
    (0x3131, 0x318e),
    (0x3200, 0x321e),
    (0x3260, 0x327e),
    (0xa960, 0xa97c),
    (0xac00, 0xd7a3),
    (0xd7b0, 0xd7c6),
    (0xd7cb, 0xd7fb),
    (0xffa0, 0xffbe),
    (0xffc2, 0xffc7),
    (0xffca, 0xffcf),
    (0xffd2, 0xffd7),
    (0xffda, 0xffdc),
];

/// Graphemes drawn about twice as wide as a Latin letter. The regex oracle tests
/// the first code point of each extended grapheme cluster.
fn wide_grapheme(grapheme: &str) -> bool {
    let Some(first) = grapheme.chars().next() else {
        return false;
    };
    in_ranges(first, HAN)
        || in_ranges(first, HIRAGANA)
        || in_ranges(first, KATAKANA)
        || in_ranges(first, HANGUL)
        || matches!(
            first,
            '\u{3000}'..='\u{303f}' | '\u{ff00}'..='\u{ff60}' | '\u{ffe0}'..='\u{ffe6}'
        )
}

fn javascript_whitespace(ch: char) -> bool {
    ch.is_whitespace() || ch == '\u{feff}'
}

/// `text.replace(/\s+/g, ' ').trim()` without losing grapheme bytes.
fn compact_whitespace(text: &str) -> String {
    let mut compact = String::new();
    let mut whitespace = false;
    for ch in text.chars() {
        if javascript_whitespace(ch) {
            whitespace = true;
        } else {
            if whitespace && !compact.is_empty() {
                compact.push(' ');
            }
            whitespace = false;
            compact.push(ch);
        }
    }
    compact
}

/// Segment through the UI prelude's maintained Unicode grapheme implementation.
fn grapheme_clusters(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut draft = Draft::new(text);
    draft.select_to(0, false);
    let mut boundaries = vec![0];
    loop {
        let before = draft.caret();
        draft.move_caret(Motion::Right, false);
        let after = draft.caret();
        if after == before {
            break;
        }
        boundaries.push(after);
        if after >= text.len() {
            break;
        }
    }
    if boundaries.last().copied() != Some(text.len()) {
        boundaries.push(text.len());
    }
    boundaries
        .windows(2)
        .map(|window| &text[window[0]..window[1]])
        .collect()
}

/// Width-weighted preview. It compacts whitespace exactly like the web component,
/// counts extended grapheme clusters rather than UTF-8 bytes or scalar values, and
/// never alters the full text used when expanded.
pub fn folded_preview(text: &str) -> Option<String> {
    let compact = compact_whitespace(text);
    let characters = grapheme_clusters(&compact);
    let mut width = 0;
    for (index, character) in characters.iter().enumerate() {
        width += if wide_grapheme(character) { 2 } else { 1 };
        if width > FOLD_WIDTH {
            return Some(format!("{}…", characters[..index].concat().trim_end()));
        }
    }
    None
}

fn activation_key(event: &KeyDownEvent) -> bool {
    !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space")
}

#[derive(Clone, Copy)]
enum ButtonGeometry {
    Small,
    FoldToggle,
    Info,
}

/// Native rendering of the web ghost small button, with the two local CSS overrides
/// owned by this package. Disabled controls keep their geometry and use opacity 0.4.
fn ghost_button(
    id: impl Into<ElementId>,
    geometry: ButtonGeometry,
    disabled: bool,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let button = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .rounded(px(radius::SM))
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(match geometry {
            ButtonGeometry::Info => p.alias_label_caption,
            _ => p.alias_label_primary,
        });
    let button = match geometry {
        ButtonGeometry::Small => button.h(px(28.)).px(px(10.)),
        ButtonGeometry::FoldToggle => button.min_h(px(24.)).px(px(0.)),
        ButtonGeometry::Info => button.size(px(20.)).p(px(0.)),
    };
    if disabled {
        return button.opacity(0.4).cursor_not_allowed();
    }
    button
        .focusable()
        .tab_index(0)
        .cursor_pointer()
        .focus_ring(cx)
        .hover(move |style| style.bg(p.alias_interactive_bg_hover))
        .active(move |style| style.bg(p.alias_interactive_bg_active))
}

pub struct ActionCard {
    proposal: Option<ActionCardProposal>,
    decision: Option<Decision>,
    fallback: Fallback,
    bodies: Bodies,
    act: SessionAct,
    session_id: String,
    expanded: bool,
    locale: Locale,
}

impl EventEmitter<Dismiss> for ActionCard {}

impl ActionCard {
    pub fn new(
        session_id: impl Into<String>,
        bodies: Bodies,
        act: SessionAct,
        locale: Locale,
    ) -> Self {
        Self {
            proposal: None,
            decision: None,
            fallback: Fallback::default(),
            bodies,
            act,
            session_id: session_id.into(),
            expanded: false,
            locale,
        }
    }

    /// Project the admitted card, its durable decision and the active locale.
    pub fn project(
        &mut self,
        proposal: Option<ActionCardProposal>,
        decision: Option<Decision>,
        locale: Locale,
        cx: &mut Context<Self>,
    ) {
        if self
            .proposal
            .as_ref()
            .map(|proposal| (&proposal.card_id, &proposal.brief))
            != proposal
                .as_ref()
                .map(|proposal| (&proposal.card_id, &proposal.brief))
        {
            self.expanded = false;
        }
        self.fallback.project(
            proposal.as_ref().map(|proposal| &proposal.card_id),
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

    fn begin_dismiss(&mut self, cx: &mut Context<Self>) {
        if let Some(dismiss) = self.fallback.begin() {
            cx.emit(dismiss.clone());
            let reply = (self.act)(&dismiss.card, Dismiss::VERB, None);
            cx.spawn(async move |card, cx| {
                let result = reply.await;
                let reply = fallback_reply(result.as_ref());
                let _ = card.update(cx, |card, cx| card.settle(dismiss, reply, cx));
            })
            .detach();
            cx.notify();
        }
    }

    fn toggle_brief(&mut self, cx: &mut Context<Self>) {
        self.expanded = !self.expanded;
        cx.notify();
    }

    fn bound_act(&self, card: &ActionCardId) -> Act {
        let act = self.act.clone();
        let card = card.clone();
        Rc::new(move |verb, payload| act(&card, verb, payload))
    }

    /// The frame-owned title and foldable brief passed to every registered body.
    fn summary(&self, proposal: &ActionCardProposal, cx: &Context<Self>) -> Div {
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
                    ghost_button("toggle-brief", ButtonGeometry::FoldToggle, false, cx)
                        .mt(px(8.))
                        .child(message(
                            self.locale,
                            if self.expanded {
                                "collapseBrief"
                            } else {
                                "expandBrief"
                            },
                        ))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_brief(cx)))
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                            if activation_key(event) {
                                cx.stop_propagation();
                                this.toggle_brief(cx);
                            }
                        })),
                )
            })
    }

    /// Complete frame-owned body used when no kind is registered or a body returns
    /// it after rejecting malformed details.
    fn fallback_body(&self, proposal: &ActionCardProposal, cx: &Context<Self>) -> Div {
        let p = cx.theme().palette;
        let mut status_keys = Vec::new();
        if self
            .decision
            .as_ref()
            .is_some_and(|decision| decision.phase == "dismissed")
        {
            status_keys.push("dismissed");
        }
        if let Some(notice) = self.fallback.notice() {
            status_keys.push(match notice {
                Notice::Unavailable => "unavailable",
                Notice::Transport => "transport",
            });
        }

        div()
            .px(px(20.))
            .pt(px(12.))
            .pb(px(20.))
            .child(self.summary(proposal, cx))
            .children(status_keys.into_iter().map(|key| {
                div()
                    .mt(px(12.))
                    .text_size(px(12.))
                    .line_height(px(19.2))
                    .text_color(p.alias_label_secondary)
                    .child(message(self.locale, key))
            }))
            .when(self.decision.is_none(), |body| {
                let enabled = self.fallback.can_dismiss();
                let button =
                    ghost_button("action-card-dismiss", ButtonGeometry::Small, !enabled, cx)
                        .child(message(self.locale, "dismiss"));
                let button = if enabled {
                    button
                        .on_click(cx.listener(|this, _, _, cx| this.begin_dismiss(cx)))
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                            if activation_key(event) {
                                cx.stop_propagation();
                                this.begin_dismiss(cx);
                            }
                        }))
                } else {
                    button
                };
                body.child(
                    div()
                        .mt(px(12.))
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(12.))
                        .child(button),
                )
            })
    }
}

impl Render for ActionCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(proposal) = &self.proposal else {
            return div();
        };
        let p = cx.theme().palette;
        let card = div()
            .my(px(16.))
            .rounded(px(radius::LG))
            .overflow_hidden()
            .bg(p.alias_bg_layer_1)
            .border(px(0.5))
            .border_color(p.alias_border_l2)
            .text_color(p.alias_label_primary);
        if let Some(registered) = self.bodies.registered(&proposal.action) {
            let frame = BodyFrame {
                proposal,
                decision: self.decision.clone(),
                session_id: &self.session_id,
                locale: self.locale,
                body_locale: registered.locale.as_str(),
                summary: self.summary(proposal, cx).into_any_element(),
                fallback: self.fallback_body(proposal, cx).into_any_element(),
                folded: Rc::new(|props: FoldedTextProps, cx| {
                    cx.new(|_| {
                        FoldedText::new(props.text, props.expand_label, props.collapse_label)
                    })
                    .into_any_element()
                }),
                act: self.bound_act(&proposal.card_id),
            };
            return card.child((registered.render)(frame, cx));
        }

        card.child(self.fallback_body(proposal, cx))
    }
}

/// Frame-owned reusable folded text exposed for kind bodies. Like the React
/// component, prop/text changes recompute the preview while local expansion state survives.
pub struct FoldedText {
    text: String,
    expand_label: String,
    collapse_label: String,
    expanded: bool,
}

impl FoldedText {
    pub fn new(
        text: impl Into<String>,
        expand_label: impl Into<String>,
        collapse_label: impl Into<String>,
    ) -> Self {
        Self {
            text: text.into(),
            expand_label: expand_label.into(),
            collapse_label: collapse_label.into(),
            expanded: false,
        }
    }

    pub fn project(
        &mut self,
        text: impl Into<String>,
        expand_label: impl Into<String>,
        collapse_label: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.text = text.into();
        self.expand_label = expand_label.into();
        self.collapse_label = collapse_label.into();
        cx.notify();
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        self.expanded = !self.expanded;
        cx.notify();
    }
}

impl EventEmitter<()> for FoldedText {}

impl Render for FoldedText {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let preview = folded_preview(&self.text);
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .mt(px(8.))
                    .text_size(px(13.))
                    .line_height(px(22.1))
                    .text_color(p.alias_label_secondary)
                    .child(if self.expanded {
                        self.text.clone()
                    } else {
                        preview.clone().unwrap_or_else(|| self.text.clone())
                    }),
            )
            .when(preview.is_some(), |text| {
                text.child(
                    ghost_button("folded-text-toggle", ButtonGeometry::FoldToggle, false, cx)
                        .mt(px(8.))
                        .child(if self.expanded {
                            self.collapse_label.clone()
                        } else {
                            self.expand_label.clone()
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.toggle(cx)))
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                            if activation_key(event) {
                                cx.stop_propagation();
                                this.toggle(cx);
                            }
                        })),
                )
            })
    }
}

/// General settings row for the Host-controlled `action-cards.enabled` switch.
pub struct SettingsRow {
    form: SettingsForm,
    writer: SettingsWriter,
    locale: Locale,
    details_focus: FocusHandle,
    details_pinned: bool,
    details_hovering: bool,
    details_focused: bool,
    details_hover_visible: bool,
    details_generation: u64,
    _details_focus_events: [GpuiSubscription; 2],
}

impl EventEmitter<SettingsWrite> for SettingsRow {}

impl SettingsRow {
    pub fn new(
        locale: Locale,
        writer: SettingsWriter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let details_focus = cx.focus_handle().tab_stop(true);
        let focus_events = [
            cx.on_focus(&details_focus, window, |row, _, cx| {
                row.focus_details(cx);
            }),
            cx.on_blur(&details_focus, window, |row, _, cx| {
                row.blur_details(cx);
            }),
        ];
        Self {
            form: SettingsForm::default(),
            writer,
            locale,
            details_focus,
            details_pinned: false,
            details_hovering: false,
            details_focused: false,
            details_hover_visible: false,
            details_generation: 0,
            _details_focus_events: focus_events,
        }
    }

    /// Project the accepted Host value and form metadata. Writes in flight remain busy;
    /// accepted values move only through this projection.
    pub fn project(
        &mut self,
        enabled: Option<bool>,
        status: SettingsStatus,
        writable: bool,
        locale: Locale,
        cx: &mut Context<Self>,
    ) {
        self.form.project(enabled, status, writable);
        self.locale = locale;
        cx.notify();
    }

    pub fn settle(&mut self, write: SettingsWrite, reply: SettingsReply, cx: &mut Context<Self>) {
        if self.form.settle(write, reply) {
            cx.notify();
        }
    }

    pub fn form(&self) -> &SettingsForm {
        &self.form
    }

    fn begin_write(&mut self, cx: &mut Context<Self>) {
        let requested = !self.form.enabled();
        if let Some(write) = self.form.begin(requested) {
            cx.emit(write.clone());
            let result = (self.writer)(requested);
            cx.spawn(async move |row, cx| {
                let accepted = result.await.ok();
                let reply = settings_reply(accepted);
                let _ = row.update(cx, |row, cx| row.settle(write, reply, cx));
            })
            .detach();
            cx.notify();
        }
    }

    fn details_visible(&self) -> bool {
        self.details_pinned || self.details_hover_visible
    }

    fn focus_details(&mut self, cx: &mut Context<Self>) {
        self.details_generation += 1;
        self.details_focused = true;
        self.details_hover_visible = true;
        cx.notify();
    }

    fn blur_details(&mut self, cx: &mut Context<Self>) {
        self.details_focused = false;
        if !self.details_hovering && !self.details_pinned && self.details_hover_visible {
            self.details_hover_visible = false;
        }
        cx.notify();
    }

    fn click_details(&mut self, cx: &mut Context<Self>) {
        self.details_generation += 1;
        self.details_focused = false;
        if self.details_pinned {
            self.details_pinned = false;
            self.details_hover_visible = false;
        } else {
            self.details_pinned = true;
            self.details_hover_visible = true;
        }
        cx.notify();
    }

    fn dismiss_details(&mut self, cx: &mut Context<Self>) {
        if !self.details_visible() {
            return;
        }
        self.details_generation += 1;
        self.details_pinned = false;
        self.details_hovering = false;
        self.details_focused = false;
        self.details_hover_visible = false;
        cx.notify();
    }

    fn hover_details(&mut self, over: bool, cx: &mut Context<Self>) {
        self.details_generation += 1;
        if !over {
            self.details_hovering = false;
            if !self.details_focused && !self.details_pinned && self.details_hover_visible {
                self.details_hover_visible = false;
                cx.notify();
            }
            return;
        }
        self.details_hovering = true;
        let generation = self.details_generation;
        cx.spawn(async move |row, cx| {
            Timer::after(TOOLTIP_DELAY).await;
            let _ = row.update(cx, |row, cx| {
                if row.details_generation == generation
                    && row.details_hovering
                    && !row.details_hover_visible
                {
                    row.details_hover_visible = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn details_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        ghost_button(
            "recommendation-settings-details",
            ButtonGeometry::Info,
            false,
            cx,
        )
        .child(icon("info-outline").size(11.))
        .track_focus(&self.details_focus)
        .on_hover(cx.listener(|this, over: &bool, _, cx| {
            this.hover_details(*over, cx);
        }))
        .on_click(cx.listener(|this, _, _, cx| this.click_details(cx)))
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
            if activation_key(event) {
                cx.stop_propagation();
                this.click_details(cx);
            } else if !event.is_held && matches!(event.keystroke.key.as_str(), "escape" | "tab") {
                cx.stop_propagation();
                this.dismiss_details(cx);
            }
        }))
    }

    fn switch_control(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = cx.theme().palette;
        let checked = self.form.enabled();
        let enabled = self.form.can_write();
        let control = div()
            .id("recommendation-settings-toggle")
            .flex()
            .flex_none()
            .items_center()
            .w(px(36.))
            .h(px(20.))
            .p(px(2.))
            .rounded_full()
            .bg(if checked {
                p.alias_brand_primary
            } else {
                p.alias_border_l3
            })
            .when(checked, |control| control.justify_end())
            .when(!checked, |control| control.justify_start())
            .child(
                div()
                    .flex_none()
                    .size(px(16.))
                    .rounded_full()
                    .bg(if checked {
                        p.alias_label_primary_foreground
                    } else {
                        p.alias_switch_thumb
                    }),
            );
        if !enabled {
            return control.opacity(0.5);
        }
        control
            .focusable()
            .tab_index(0)
            .cursor_pointer()
            .focus_ring(cx)
            .on_click(cx.listener(|this, _, _, cx| this.begin_write(cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if activation_key(event) {
                    cx.stop_propagation();
                    this.begin_write(cx);
                }
            }))
    }

    fn details_tooltip(&self, cx: &App) -> Div {
        let p = cx.theme().palette;
        div()
            .absolute()
            .top(px(28.))
            .left(px(-140.))
            .max_w(px(300.))
            .px(px(7.))
            .py(px(3.))
            .rounded(px(radius::SM))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .text_size(px(13.))
            .line_height(px(20.))
            .child(message(self.locale, "settings.details"))
    }
}

impl Render for SettingsRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let text = |key| message(self.locale, key);
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(24.))
            .py(px(16.))
            .border_b(px(0.5))
            .border_color(p.alias_border_l2)
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .text_color(p.alias_label_primary)
                            .child(text("settings.title")),
                    )
                    .child(
                        div()
                            .relative()
                            .mt(px(4.))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(p.alias_label_secondary)
                            .child(div().min_w_0().child(text("settings.description")))
                            .child(self.details_button(cx))
                            .when(self.details_visible(), |row| {
                                row.child(self.details_tooltip(cx))
                            }),
                    )
                    .when(self.form.failed(), |row| {
                        row.child(div().child(text("settings.error")))
                    }),
            )
            .child(self.switch_control(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folded_preview_counts_grapheme_clusters_and_wide_scripts_like_the_web_test() {
        assert_eq!(folded_preview(&"字".repeat(130)), None);
        assert_eq!(
            folded_preview(&"字".repeat(131)),
            Some(format!("{}…", "字".repeat(130)))
        );

        let prefix = "计".repeat(129) + "👩🏽‍💻";
        assert_eq!(folded_preview(&prefix), None);
        let long = format!("{prefix}\n\n保留完整方案，点击创建后交给 Creator。");
        assert_eq!(folded_preview(&long), Some(format!("{prefix}…")));
    }

    #[test]
    fn folded_preview_compacts_whitespace_before_measuring() {
        let short = "Keep my task count visible.\n\nPersist across conversations.\nVerify removal.";
        assert_eq!(folded_preview(short), None);
        let repeated = format!("{}   \n\t{}", "a".repeat(258), "b");
        assert_eq!(folded_preview(&repeated), None);
        let overflowing = format!("{}   \n\t{}", "a".repeat(258), "bc");
        assert_eq!(
            folded_preview(&overflowing),
            Some(format!("{} b…", "a".repeat(258)))
        );
    }
}
