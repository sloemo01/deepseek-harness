use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale,
    composer::{ComposerInput, ComposerInputEvent, Draft, Motion},
    futures::{StreamExt, channel::mpsc},
    gpui::{
        self, App, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
        IntoElement, KeyDownEvent, Render, Stateful, Subscription, Task, Window, div, prelude::*,
        px,
    },
    icon,
    metrics::radius,
};

use super::{
    CUSTOM_MAX_UTF16, Command, Form, Location, PageData, Phase, Projection, Reply, Slot, Verb,
    copy::{frame_message, message},
    info_store::{CreationInfoStore, CreationInfoSubscription},
};

pub struct CreatorDetails {
    pub title: String,
    pub brief: String,
    pub initial_content: Option<String>,
}

pub struct Preference;

pub struct CreatorCard {
    details: CreatorDetails,
    form: Form,
    decision_present: bool,
    phase: Option<Phase>,
    proposed_slot: Slot,
    receipt: Option<PageData>,
    info_store: CreationInfoStore,
    _info_observation: InfoObservation,
    locale: Locale,
    brief_expanded: bool,
    initial_expanded: bool,
    locations_open: bool,
    location_highlight: Option<Location>,
    location_focus: FocusHandle,
    menu_focus: FocusHandle,
    editor: Option<(Entity<ComposerInput>, Subscription)>,
}

impl EventEmitter<Preference> for CreatorCard {}
impl EventEmitter<Command> for CreatorCard {}

fn limit_custom(text: &str) -> &str {
    let mut len = 0;
    for (index, ch) in text.char_indices() {
        len += ch.len_utf16();
        if len > CUSTOM_MAX_UTF16 {
            return &text[..index];
        }
    }
    text
}

/// Whether the first scalar of a grapheme is in a script or punctuation range
/// the source counts as two Latin-letter widths.
fn wide_grapheme(grapheme: &str) -> bool {
    let Some(ch) = grapheme.chars().next() else {
        return false;
    };
    matches!(ch,
        '\u{1100}'..='\u{11ff}' | '\u{2e80}'..='\u{2e99}' | '\u{2e9b}'..='\u{2ef3}' |
        '\u{2f00}'..='\u{2fd5}' | '\u{3000}'..='\u{303f}' | '\u{3041}'..='\u{3096}' |
        '\u{309d}'..='\u{309f}' | '\u{30a1}'..='\u{30fa}' | '\u{30fd}'..='\u{30ff}' |
        '\u{3131}'..='\u{318e}' | '\u{31f0}'..='\u{321e}' | '\u{3260}'..='\u{327e}' |
        '\u{32d0}'..='\u{32fe}' | '\u{3300}'..='\u{3357}' | '\u{3400}'..='\u{4dbf}' |
        '\u{4e00}'..='\u{9fff}' | '\u{a960}'..='\u{a97c}' | '\u{ac00}'..='\u{d7a3}' |
        '\u{d7b0}'..='\u{d7c6}' | '\u{d7cb}'..='\u{d7fb}' | '\u{f900}'..='\u{fa6d}' |
        '\u{fa70}'..='\u{fad9}' | '\u{ff00}'..='\u{ff60}' | '\u{ff66}'..='\u{ff6f}' |
        '\u{ff71}'..='\u{ff9d}' | '\u{ffa0}'..='\u{ffbe}' | '\u{ffc2}'..='\u{ffc7}' |
        '\u{ffca}'..='\u{ffcf}' | '\u{ffd2}'..='\u{ffd7}' | '\u{ffda}'..='\u{ffdc}' |
        '\u{ffe0}'..='\u{ffe6}' | '\u{16fe2}'..='\u{16fe3}' | '\u{16ff0}'..='\u{16ff6}' |
        '\u{1aff0}'..='\u{1aff3}' | '\u{1aff5}'..='\u{1affb}' | '\u{1affd}'..='\u{1affe}' |
        '\u{1b000}'..='\u{1b122}' | '\u{1b132}' | '\u{1b150}'..='\u{1b152}' |
        '\u{1b155}' | '\u{1b164}'..='\u{1b167}' | '\u{1f200}' |
        '\u{20000}'..='\u{2a6df}' | '\u{2a700}'..='\u{2b81d}' | '\u{2b820}'..='\u{2cead}' |
        '\u{2ceb0}'..='\u{2ebe0}' | '\u{2ebf0}'..='\u{2ee5d}' | '\u{2f800}'..='\u{2fa1d}' |
        '\u{30000}'..='\u{3134a}' | '\u{31350}'..='\u{33479}'
    )
}

/// Segments text with the same Unicode implementation used by the shared
/// native text input, without exposing caret state to this card.
fn graphemes(text: &str) -> Vec<&str> {
    let mut draft = Draft::new(text);
    draft.select_to(0, false);
    let mut parts = Vec::new();
    loop {
        let start = draft.caret();
        draft.move_caret(Motion::Right, false);
        let end = draft.caret();
        if end == start {
            break;
        }
        parts.push(&text[start..end]);
    }
    parts
}

/// Preview omitted by the shared folded-text contract. The compacted preview,
/// not the full text, is measured; wide graphemes count twice.
fn folded_preview(text: &str) -> Option<String> {
    let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let characters = graphemes(&compact);
    let mut width = 0;
    for (index, character) in characters.iter().enumerate() {
        width += if wide_grapheme(character) { 2 } else { 1 };
        if width > 260 {
            return Some(format!("{}…", characters[..index].concat().trim_end()));
        }
    }
    None
}

/// Keeps the native entity subscribed to the shared preference store. The
/// channel coalesces synchronous store bursts into one GPUI notification.
struct InfoObservation {
    _subscription: CreationInfoSubscription,
    _task: Task<()>,
}

fn observe_info_store(store: &CreationInfoStore, cx: &mut Context<CreatorCard>) -> InfoObservation {
    let (tx, mut rx) = mpsc::unbounded::<()>();
    let subscription = store.subscribe(std::rc::Rc::new(move || {
        let _ = tx.unbounded_send(());
    }));
    let task = cx.spawn(async move |this, cx| {
        while rx.next().await.is_some() {
            while rx.try_recv().is_ok() {}
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        }
    });
    InfoObservation {
        _subscription: subscription,
        _task: task,
    }
}

impl CreatorCard {
    pub fn new(
        details: CreatorDetails,
        proposed_slot: Slot,
        locale: Locale,
        info_store: CreationInfoStore,
        cx: &mut Context<Self>,
    ) -> Self {
        let info_observation = observe_info_store(&info_store, cx);
        Self {
            details,
            form: Form::default(),
            decision_present: false,
            phase: None,
            proposed_slot,
            receipt: None,
            info_store,
            _info_observation: info_observation,
            locale,
            brief_expanded: false,
            initial_expanded: false,
            locations_open: false,
            location_highlight: None,
            location_focus: cx.focus_handle(),
            menu_focus: cx.focus_handle(),
            editor: None,
        }
    }

    fn dismissed(&self) -> bool {
        self.info_store.snapshot()
    }

    fn projection_with<'a>(&self, data: Option<&'a PageData>) -> Projection<'a> {
        Projection {
            decision_present: self.decision_present,
            phase: self.phase,
            proposed_slot: self.proposed_slot,
            data,
        }
    }

    pub fn project(&mut self, projection: Projection<'_>, locale: Locale, cx: &mut Context<Self>) {
        self.decision_present = projection.decision_present;
        self.phase = projection.phase;
        self.receipt = projection.data.cloned();
        self.proposed_slot = projection.proposed_slot;
        self.locale = locale;
        if !projection.offer() {
            self.locations_open = false;
            self.location_highlight = None;
            self.editor = None;
        }
        cx.notify();
    }

    pub fn settle(&mut self, command: Command, reply: Reply, cx: &mut Context<Self>) {
        if self.form.settle(command, reply) {
            cx.notify();
        }
    }

    fn close_locations(
        &mut self,
        restore_focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.locations_open = false;
        self.location_highlight = None;
        if restore_focus {
            window.focus(&self.location_focus);
        }
        cx.notify();
    }

    fn toggle_locations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.locations_open = !self.locations_open;
        if self.locations_open {
            self.location_highlight = Some(Location::Slot(Slot::RightSidebar));
            window.focus(&self.menu_focus);
        } else {
            self.location_highlight = None;
        }
        cx.notify();
    }

    fn location_key(&mut self, key: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        const OPTIONS: [Location; 4] = [
            Location::Slot(Slot::RightSidebar),
            Location::Slot(Slot::Page),
            Location::Slot(Slot::LeftSidebar),
            Location::Custom,
        ];
        let modifiers = key.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        let name = key.keystroke.key.as_str();
        if name == "escape" || (name == "tab" && modifiers.shift) {
            self.close_locations(true, window, cx);
            cx.stop_propagation();
            return;
        }
        if matches!(name, "up" | "down" | "home" | "end") {
            let current = self
                .location_highlight
                .and_then(|current| OPTIONS.into_iter().position(|option| option == current));
            let len = OPTIONS.len();
            let next = match name {
                "home" => 0,
                "end" => len - 1,
                "up" => current.map_or(len - 1, |index| (index + len - 1) % len),
                _ => current.map_or(0, |index| (index + 1) % len),
            };
            self.location_highlight = Some(OPTIONS[next]);
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if matches!(name, "enter" | "space" | "tab") && !key.is_held {
            let location = self
                .location_highlight
                .unwrap_or(Location::Slot(Slot::RightSidebar));
            self.choose(location, window, cx);
            cx.stop_propagation();
        }
    }

    fn choose(&mut self, location: Location, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.pending().is_some() {
            return;
        }
        self.form.select(location);
        self.locations_open = false;
        self.location_highlight = None;
        if location == Location::Custom {
            self.ensure_editor(window, cx);
            if let Some((editor, _)) = &self.editor {
                window.focus(&editor.read(cx).focus_handle(cx));
            }
        } else {
            window.focus(&self.location_focus);
        }
        cx.notify();
    }

    fn ensure_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_some() {
            return;
        }
        let text = self
            .form
            .custom()
            .or(self
                .receipt
                .as_ref()
                .and_then(|data| data.custom_location.as_deref()))
            .unwrap_or_default();
        let draft = Draft::new(limit_custom(text));
        let label = message(self.locale, "customPlaceholder");
        let editor = cx.new(|cx| ComposerInput::new(draft, label, cx));
        let subscription = cx.subscribe_in(&editor, window, |this, editor, event, _, cx| {
            if matches!(event, ComposerInputEvent::DraftChanged) {
                let text = editor.read(cx).draft().text();
                let bounded = limit_custom(text).to_owned();
                if text != bounded {
                    editor.update(cx, |editor, cx| editor.set_draft(Draft::new(&bounded), cx));
                }
                this.form.set_custom(bounded);
                cx.notify();
            }
        });
        self.editor = Some((editor, subscription));
    }

    fn run(&mut self, verb: Verb, cx: &mut Context<Self>) {
        let receipt = self.receipt.clone();
        let projection = self.projection_with(receipt.as_ref());
        let before = self.dismissed();
        let mut dismissed = before;
        if let Some(command) = self.form.begin(&projection, verb, &mut dismissed) {
            self.locations_open = false;
            self.location_highlight = None;
            if !before && dismissed {
                self.info_store.set(true);
                cx.emit(Preference);
            }
            cx.emit(command);
            cx.notify();
        }
    }

    fn toggle_info(&mut self, cx: &mut Context<Self>) {
        let receipt = self.receipt.clone();
        let projection = self.projection_with(receipt.as_ref());
        let before = self.dismissed();
        let mut dismissed = before;
        self.form.toggle_info(&projection, &mut dismissed);
        if !before && dismissed {
            self.info_store.set(true);
            cx.emit(Preference);
        }
        cx.notify();
    }

    fn action(
        &self,
        verb: Verb,
        key: &'static str,
        primary: bool,
        disabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        button(verb.wire(), primary, disabled, cx)
            .child(message(self.locale, key))
            .when(!disabled, |button| {
                button
                    .on_click(cx.listener(move |this, _, _, cx| this.run(verb, cx)))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if activation_key(event) {
                            cx.stop_propagation();
                            this.run(verb, cx);
                        }
                    }))
            })
    }
}

fn location_key(location: Location) -> &'static str {
    match location {
        Location::Slot(slot) => slot.wire(),
        Location::Custom => "custom",
    }
}

fn activation_key(event: &KeyDownEvent) -> bool {
    !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space")
}

fn button(id: &'static str, primary: bool, disabled: bool, cx: &App) -> Stateful<Div> {
    let p = cx.theme().palette;
    let button = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .h(px(28.))
        .px(px(10.))
        .rounded(px(radius::SM))
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(p.alias_label_primary)
        .when(primary, |button| {
            button
                .bg(p.alias_button_primary_fill)
                .text_color(p.alias_label_primary_foreground)
        });
    if disabled {
        return button.opacity(0.4);
    }
    button
        .focusable()
        .tab_index(0)
        .focus_ring_inset(cx)
        .cursor_pointer()
        .hover(move |row| {
            row.bg(if primary {
                p.alias_button_primary_hover
            } else {
                p.alias_interactive_bg_hover
            })
        })
        .active(move |row| {
            row.bg(if primary {
                p.alias_button_primary_dimmed
            } else {
                p.alias_interactive_bg_active
            })
        })
}

fn fold_toggle(id: &'static str, label: &'static str, cx: &App) -> Stateful<Div> {
    let p = cx.theme().palette;
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .min_h(px(24.))
        .rounded(px(radius::SM))
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(p.alias_label_primary)
        .focusable()
        .tab_index(0)
        .focus_ring_inset(cx)
        .cursor_pointer()
        .hover(move |row| row.bg(p.alias_interactive_bg_hover))
        .active(move |row| row.bg(p.alias_interactive_bg_active))
        .child(label)
}

struct InfoTooltip(&'static str);

impl Render for InfoTooltip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let width = window.viewport_size().width;
        div()
            .max_w((width - px(24.)).max(px(0.)).min(width * 0.5))
            .px(px(7.))
            .py(px(3.))
            .rounded(px(radius::SM))
            .bg(p.alias_tooltip_bg)
            .text_size(px(13.))
            .line_height(px(20.))
            .text_color(p.alias_tooltip_label)
            .child(self.0)
    }
}

impl Render for CreatorCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let receipt = self.receipt.clone();
        let projection = self.projection_with(receipt.as_ref());
        let p = cx.theme().palette;
        let location = self.form.location(&projection);
        let offer = projection.offer();
        let info = self.form.info_open(&projection, self.dismissed());
        let pending = self.form.pending();
        let busy = pending.is_some();
        if offer && location == Location::Custom {
            self.ensure_editor(window, cx);
        }
        let text = |key: &str| message(self.locale, key);

        let mut info_button = button("creator-info", false, false, cx)
            .w(px(28.))
            .px(px(0.))
            .text_color(p.alias_label_secondary)
            .child(icon("warning-triangle-outline").size(14.))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_info(cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if activation_key(event) {
                    cx.stop_propagation();
                    this.toggle_info(cx);
                }
            }));
        if !info {
            let label = text("creationInfo");
            info_button = info_button.tooltip(move |_, cx| cx.new(|_| InfoTooltip(label)).into());
        }

        let header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_x(px(12.))
            .gap_y(px(8.))
            .px(px(20.))
            .pt(px(12.))
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(p.alias_label_secondary)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(text("heading"))
                    .child(info_button),
            )
            .children(self.phase.map(|phase| {
                div()
                    .text_color(p.alias_label_primary)
                    .child(text(phase.wire()))
            }));

        let mut body = div().px(px(20.)).pt(px(12.)).pb(px(20.)).child(
            div()
                .text_size(px(16.))
                .line_height(px(24.))
                .font_weight(FontWeight::MEDIUM)
                .child(self.details.title.clone()),
        );

        let brief_preview = folded_preview(&self.details.brief);
        let brief = if self.brief_expanded {
            self.details.brief.clone()
        } else {
            brief_preview
                .clone()
                .unwrap_or_else(|| self.details.brief.clone())
        };
        body = body.child(
            div()
                .mt(px(8.))
                .text_size(px(13.))
                .line_height(px(22.1))
                .text_color(p.alias_label_secondary)
                .child(brief),
        );
        if brief_preview.is_some() {
            body = body.child(
                div().mt(px(8.)).child(
                    fold_toggle(
                        "creator-brief-expand",
                        frame_message(
                            self.locale,
                            if self.brief_expanded {
                                "collapseBrief"
                            } else {
                                "expandBrief"
                            },
                        ),
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.brief_expanded = !this.brief_expanded;
                        cx.notify();
                    }))
                    .on_key_down(cx.listener(
                        |this, event: &KeyDownEvent, _, cx| {
                            if activation_key(event) {
                                cx.stop_propagation();
                                this.brief_expanded = !this.brief_expanded;
                                cx.notify();
                            }
                        },
                    )),
                ),
            );
        }

        if let Some(initial) = &self.details.initial_content {
            let preview = folded_preview(initial);
            let shown = if self.initial_expanded {
                initial.clone()
            } else {
                preview.clone().unwrap_or_else(|| initial.clone())
            };
            let mut section = div()
                .mt(px(12.))
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(19.2))
                        .text_color(p.alias_label_secondary)
                        .child(text("initialContent")),
                )
                .child(
                    div()
                        .mt(px(8.))
                        .text_size(px(13.))
                        .line_height(px(22.1))
                        .text_color(p.alias_label_secondary)
                        .child(shown),
                );
            if preview.is_some() {
                section = section.child(
                    div().mt(px(8.)).child(
                        fold_toggle(
                            "creator-initial-expand",
                            text(if self.initial_expanded {
                                "collapseContent"
                            } else {
                                "expandContent"
                            }),
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.initial_expanded = !this.initial_expanded;
                            cx.notify();
                        }))
                        .on_key_down(cx.listener(
                            |this, event: &KeyDownEvent, _, cx| {
                                if activation_key(event) {
                                    cx.stop_propagation();
                                    this.initial_expanded = !this.initial_expanded;
                                    cx.notify();
                                }
                            },
                        )),
                    ),
                );
            }
            body = body.child(section);
        }

        if self.phase != Some(Phase::Failed)
            && let Some(application) = receipt.as_ref().and_then(|data| data.application)
            && let Some(key) = application.status_key()
        {
            body = body.child(
                div()
                    .mt(px(12.))
                    .text_size(px(12.))
                    .line_height(px(19.2))
                    .text_color(p.alias_label_secondary)
                    .child(text(key)),
            );
        }
        if let Some(key) = self.form.error() {
            body = body.child(
                div()
                    .mt(px(12.))
                    .text_size(px(12.))
                    .line_height(px(19.2))
                    .text_color(p.alias_label_secondary)
                    .child(text(key)),
            );
        }

        if offer {
            let options = [
                Location::Slot(Slot::RightSidebar),
                Location::Slot(Slot::Page),
                Location::Slot(Slot::LeftSidebar),
                Location::Custom,
            ];
            let custom_text = self
                .form
                .custom()
                .or(receipt
                    .as_ref()
                    .and_then(|data| data.custom_location.as_deref()))
                .unwrap_or_default();
            let blocked = busy || (location == Location::Custom && custom_text.trim().is_empty());
            let location_name = text(location_key(location));
            let location_anchor = button("creator-location", false, busy, cx)
                .gap(px(8.))
                .text_size(px(13.))
                .border(px(0.5))
                .border_color(p.alias_border_l3)
                .child(location_name)
                .child(icon("chevron-down-outline").size(14.))
                .track_focus(&self.location_focus)
                .when(!busy, |button| {
                    button
                        .on_click(
                            cx.listener(|this, _, window, cx| this.toggle_locations(window, cx)),
                        )
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                            if activation_key(event) {
                                cx.stop_propagation();
                                this.toggle_locations(window, cx);
                            }
                        }))
                });
            let location_row = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .min_w_0()
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(19.2))
                        .text_color(p.alias_label_secondary)
                        .child(text("location")),
                )
                .child(
                    div()
                        .relative()
                        .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                            if this.locations_open {
                                this.close_locations(false, window, cx);
                            }
                        }))
                        .child(location_anchor)
                        .when(self.locations_open && !busy, |anchor| {
                            anchor.child(
                                div().absolute().top(px(32.)).left(px(0.)).child(
                                    gpui::deferred(
                                        gpui::anchored().snap_to_window_with_margin(px(12.)).child(
                                            div()
                                                .id("creator-location-menu")
                                                .w(px(264.))
                                                .max_w(
                                                    (window.viewport_size().width - px(24.))
                                                        .max(px(0.)),
                                                )
                                                .max_h(
                                                    (window.viewport_size().height - px(24.))
                                                        .max(px(0.)),
                                                )
                                                .overflow_y_scroll()
                                                .occlude()
                                                .track_focus(&self.menu_focus)
                                                .p(px(4.))
                                                .rounded(px(radius::MD))
                                                .bg(p.specific_menu)
                                                .shadow(
                                                    cx.theme()
                                                        .elevation_prominent(p.alias_border_l1),
                                                )
                                                .on_key_down(cx.listener(
                                                    |this, key: &KeyDownEvent, window, cx| {
                                                        this.location_key(key, window, cx)
                                                    },
                                                ))
                                                .children(options.into_iter().map(|option| {
                                                    let key = location_key(option);
                                                    let selected = option == location;
                                                    div()
                                                        .id(key)
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(5.))
                                                        .w_full()
                                                        .min_h(px(24.))
                                                        .px(px(6.))
                                                        .py(px(2.))
                                                        .rounded(px(radius::SM))
                                                        .text_size(px(11.))
                                                        .line_height(px(17.))
                                                        .text_color(p.alias_label_primary)
                                                        .focusable()
                                                        .tab_index(0)
                                                        .cursor_pointer()
                                                        .when(
                                                            self.location_highlight == Some(option),
                                                            |row| {
                                                                row.bg(p.alias_interactive_bg_hover)
                                                            },
                                                        )
                                                        .hover(move |row| {
                                                            row.bg(p.alias_interactive_bg_hover)
                                                        })
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(2.))
                                                                .line_height(px(16.5))
                                                                .child(div().child(text(key)))
                                                                .child(
                                                                    div()
                                                                        .text_size(px(12.))
                                                                        .line_height(px(18.))
                                                                        .text_color(
                                                                            p.alias_label_secondary,
                                                                        )
                                                                        .child(text(&format!(
                                                                            "{key}Hint"
                                                                        ))),
                                                                ),
                                                        )
                                                        .when(selected, |row| {
                                                            row.child(
                                                                icon("check-outline").size(12.),
                                                            )
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.choose(option, window, cx)
                                                            },
                                                        ))
                                                })),
                                        ),
                                    )
                                    .with_priority(1100),
                                ),
                            )
                        }),
                );

            let mut controls = div()
                .mt(px(16.))
                .pt(px(16.))
                .border_t(px(0.5))
                .border_color(p.alias_border_l1)
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(12.))
                .child(location_row);

            if location == Location::Custom {
                let custom_editor = self.editor.as_ref().map(|(editor, _)| editor.clone());
                controls = controls.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .id("creator-custom-label")
                                .text_size(px(12.))
                                .line_height(px(19.2))
                                .text_color(p.alias_label_secondary)
                                .child(text("customLabel"))
                                .when_some(custom_editor.clone(), |label, editor| {
                                    label.on_click(cx.listener(move |_, _, window, cx| {
                                        let focus = editor.read(cx).focus_handle(cx);
                                        window.focus(&focus);
                                    }))
                                }),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_h(px(72.))
                                .px(px(10.))
                                .py(px(8.))
                                .border(px(0.5))
                                .border_color(p.alias_border_l4)
                                .rounded(px(radius::MD))
                                .bg(p.alias_bg_layer_1)
                                .text_color(p.alias_label_primary)
                                .text_size(px(13.))
                                .line_height(px(22.1))
                                .children(custom_editor.clone().filter(|_| !busy))
                                .when(busy, |field| {
                                    field.children(
                                        self.form.custom().map(str::to_owned).or(receipt
                                            .as_ref()
                                            .and_then(|data| data.custom_location.clone())),
                                    )
                                }),
                        ),
                );
            }

            body = body.child(
                controls.child(
                    div()
                        .ml_auto()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(self.action(Verb::Dismiss, "dismiss", false, busy, cx))
                                .child(self.action(
                                    Verb::Create,
                                    if pending == Some(Verb::Create) {
                                        "starting"
                                    } else if self.decision_present {
                                        "retry"
                                    } else {
                                        "create"
                                    },
                                    true,
                                    blocked,
                                    cx,
                                )),
                        ),
                ),
            );
        } else {
            let action = match self.phase {
                Some(Phase::Creating) => Some((
                    Verb::Cancel,
                    if busy { "cancelling" } else { "cancel" },
                    false,
                )),
                Some(Phase::Installed | Phase::Kept) => Some((Verb::Undo, "undo", false)),
                Some(Phase::Removed) => Some((
                    Verb::Restore,
                    if busy { "restoring" } else { "restore" },
                    true,
                )),
                _ => None,
            };
            let placement = receipt.as_ref().and_then(|data| {
                data.custom_location.clone().or(Some(match data.slot {
                    Slot::RightSidebar => text("sidebar-right").to_owned(),
                    Slot::Page => text("page").to_owned(),
                    Slot::LeftSidebar => text("sidebar-left").to_owned(),
                }))
            });
            let fallback_placement = text(match self.proposed_slot {
                Slot::RightSidebar => "sidebar-right",
                Slot::Page => "page",
                Slot::LeftSidebar => "sidebar-left",
            })
            .to_owned();
            body =
                body.child(
                    div()
                        .mt(px(16.))
                        .pt(px(12.))
                        .border_t(px(0.5))
                        .border_color(p.alias_border_l1)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .child(
                            div()
                                .min_w_0()
                                .text_size(px(12.))
                                .line_height(px(19.2))
                                .text_color(p.alias_label_secondary)
                                .child(format!(
                                    "{} · {}",
                                    text("location"),
                                    placement.unwrap_or(fallback_placement)
                                )),
                        )
                        .children(action.map(|(verb, label, primary)| {
                            self.action(verb, label, primary, busy, cx)
                        })),
                );
        }

        div()
            .child(header)
            .when(info, |root| {
                root.child(
                    div()
                        .mx(px(20.))
                        .mt(px(12.))
                        .p(px(12.))
                        .rounded(px(radius::MD))
                        .bg(p.alias_bg_module_platform)
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .text_size(px(13.))
                        .line_height(px(22.1))
                        .children(
                            [
                                "creationMethod",
                                "creationCost",
                                "creationBackground",
                                "sourceRetained",
                            ]
                            .into_iter()
                            .filter(|key| {
                                *key != "sourceRetained"
                                    || receipt
                                        .as_ref()
                                        .is_some_and(|data| data.bundle_name.is_some())
                            })
                            .map(|key| {
                                div()
                                    .when(key == "creationCost", |row| {
                                        row.font_weight(FontWeight::MEDIUM)
                                    })
                                    .child(text(key))
                            }),
                        ),
                )
            })
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_text_limit_does_not_split_utf16_surrogate_pairs() {
        let prefix = "a".repeat(CUSTOM_MAX_UTF16 - 1);
        assert_eq!(limit_custom(&format!("{prefix}🐋")), prefix);
        let exact = format!("{}🐋", "a".repeat(CUSTOM_MAX_UTF16 - 2));
        assert_eq!(limit_custom(&exact), exact);
    }

    #[test]
    fn folded_preview_counts_wide_graphemes_without_splitting_clusters() {
        assert_eq!(folded_preview(&"字".repeat(130)), None);
        assert_eq!(
            folded_preview(&"字".repeat(131)),
            Some(format!("{}…", "字".repeat(130)))
        );
        let family = "👨\u{200d}👩\u{200d}👧\u{200d}👦";
        assert_eq!(
            folded_preview(&family.repeat(261)),
            Some(format!("{}…", family.repeat(260)))
        );
        assert_eq!(folded_preview("  one\n\t two  "), None);
    }
}
