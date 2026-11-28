use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale,
    components::truncated,
    composer::{ComposerInput, ComposerInputEvent, Draft},
    gpui::{
        App, Context, Div, ElementId, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
        IntoElement, KeyDownEvent, KeyUpEvent, ModifiersChangedEvent, Render, Stateful,
        Subscription, Window, div, prelude::*, px,
    },
    icon,
};

use super::{
    Capture, Chord, Down, KeyResolver, Platform, Reference, Review, copy::message, review,
    row_sort_key,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Application,
    Input,
    Menus,
    Approval,
}

impl Group {
    fn key(self) -> &'static str {
        match self {
            Self::Application => "application",
            Self::Input => "input",
            Self::Menus => "menus",
            Self::Approval => "approval",
        }
    }
}

#[derive(Clone)]
pub struct Row {
    pub id: String,
    pub label: String,
    pub group: Group,
    pub keys: Vec<String>,
    pub editable: bool,
    pub modified: bool,
}

#[derive(Default)]
pub struct Snapshot {
    pub rows: Vec<Row>,
    pub revision: u64,
    pub ready: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Write {
    Bind {
        id: String,
        binding: Option<Chord>,
        revision: u64,
    },
    Reset {
        id: Option<String>,
        revision: u64,
    },
}

type Validate = Rc<dyn Fn(&str, &Chord) -> (Option<&'static str>, Vec<String>)>;
type Describe = Rc<dyn Fn(&Chord) -> String>;

enum Feedback {
    Copy(&'static str),
    Conflict(Vec<String>),
}

struct Edit {
    id: String,
    revision: u64,
    preview: Option<Chord>,
    draft: Option<Chord>,
}

pub struct ReferenceView {
    reference: Reference,
    snapshot: Snapshot,
    capture: Capture,
    describe: Describe,
    validate: Validate,
    locale: Locale,
    editor: Option<Edit>,
    feedback: Option<Feedback>,
    reset: Option<u64>,
    search: Option<(Entity<ComposerInput>, Subscription)>,
    focus: FocusHandle,
    recording_focus: FocusHandle,
    blur_recording: Option<Subscription>,
    return_focus: Option<FocusHandle>,
    pending: Option<Write>,
}

impl EventEmitter<Write> for ReferenceView {}

impl ReferenceView {
    pub fn new(
        locale: Locale,
        platform: Platform,
        resolver: KeyResolver,
        describe: Describe,
        validate: Validate,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            reference: Reference::default(),
            snapshot: Snapshot::default(),
            capture: Capture::new(platform, resolver),
            describe,
            validate,
            locale,
            editor: None,
            feedback: None,
            reset: None,
            search: None,
            focus: cx.focus_handle(),
            recording_focus: cx.focus_handle(),
            blur_recording: None,
            return_focus: None,
            pending: None,
        }
    }

    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_none() {
            self.return_focus = window.focused(cx);
            let input =
                cx.new(|cx| ComposerInput::new(Draft::new(""), message(self.locale, "search"), cx));
            let sub = cx.subscribe(&input, |this, input, event, cx| {
                if matches!(event, ComposerInputEvent::DraftChanged) {
                    this.reference.query = input.read(cx).draft().text().to_owned();
                    cx.notify();
                }
            });
            self.search = Some((input, sub));
        }
        self.reference.open();
        self.focus_search(window, cx);
        cx.notify();
    }

    pub fn project(&mut self, snapshot: Snapshot, locale: Locale, cx: &mut Context<Self>) {
        self.snapshot = snapshot;
        self.locale = locale;
        if let Some((search, _)) = &self.search {
            search.update(cx, |search, cx| {
                search.set_placeholder(message(locale, "search"), cx)
            });
        }
        if self.editor.as_ref().is_some_and(|editor| {
            !self
                .snapshot
                .rows
                .iter()
                .any(|row| row.id == editor.id && row.editable)
        }) {
            self.editor = None;
            self.capture.reset();
        }
        cx.notify();
    }

    pub fn settle(
        &mut self,
        write: &Write,
        success: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending.as_ref() != Some(write) {
            return;
        }
        self.pending = None;
        self.feedback = Some(Feedback::Copy(if success {
            "saved"
        } else {
            "write-failed"
        }));
        if success {
            self.editor = None;
            self.reset = None;
            self.focus_search(window, cx);
        }
        cx.notify();
    }

    fn focus_search(&self, window: &mut Window, cx: &Context<Self>) {
        if let Some((search, _)) = &self.search {
            window.focus(&search.read(cx).focus_handle(cx));
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reference.close();
        self.search = None;
        self.blur_recording = None;
        self.editor = None;
        self.reset = None;
        self.capture.reset();
        self.feedback = None;
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus);
        }
        cx.notify();
    }

    fn start_edit(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.snapshot.ready || self.pending.is_some() || self.reset.is_some() {
            return;
        }
        self.capture.reset();
        self.feedback = None;
        self.editor = Some(Edit {
            id,
            revision: self.snapshot.revision,
            preview: None,
            draft: None,
        });
        let focus = self.recording_focus.clone();
        self.blur_recording = Some(cx.on_focus_out(&focus, window, |this, _, _, cx| {
            this.capture.reset();
            if let Some(edit) = &mut this.editor {
                edit.preview = None;
            }
            cx.notify();
        }));
        window.focus(&focus);
        cx.notify();
    }

    fn submit(&mut self, binding: Option<Chord>, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        let Some(editor) = &mut self.editor else {
            return;
        };
        editor.preview = None;
        editor.draft = binding.clone();
        let (issue, conflicts) = binding.as_ref().map_or((None, Vec::new()), |binding| {
            if binding
                .modifiers
                .iter()
                .all(|key| *key == super::Modifier::Shift)
            {
                (Some("modifier-required"), Vec::new())
            } else {
                (self.validate)(&editor.id, binding)
            }
        });
        match review(
            &editor.id,
            editor.revision,
            self.snapshot.revision,
            self.snapshot.ready,
            issue,
            conflicts,
        ) {
            Review::Issue(key) => self.feedback = Some(Feedback::Copy(key)),
            Review::Conflict(conflicts) => self.feedback = Some(Feedback::Conflict(conflicts)),
            Review::Stale => self.feedback = Some(Feedback::Copy("stale")),
            Review::NotReady => self.feedback = Some(Feedback::Copy("not-ready")),
            Review::Save { revision } => {
                let write = Write::Bind {
                    id: editor.id.clone(),
                    binding,
                    revision,
                };
                self.send(write, cx);
            }
        }
        cx.notify();
    }

    fn send(&mut self, write: Write, cx: &mut Context<Self>) {
        if self.pending.is_none() {
            self.pending = Some(write.clone());
            self.feedback = None;
            cx.emit(write);
            cx.notify();
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.recording_focus.is_focused(window);
        if !focused {
            return;
        }
        match self.capture.down(event, focused, self.pending.is_some()) {
            Down::Pass => return,
            Down::Consume => {}
            Down::Close => {
                self.editor = None;
                self.focus_search(window, cx);
            }
            Down::Clear => {
                if let Some(editor) = &mut self.editor {
                    editor.preview = None;
                }
            }
            Down::TooManyKeys => self.feedback = Some(Feedback::Copy("too-many-keys")),
            Down::Unsupported => self.feedback = Some(Feedback::Copy("unsupported-key")),
            Down::Preview(binding) => {
                if let Some(editor) = &mut self.editor {
                    editor.preview = Some(binding);
                }
                self.feedback = None;
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn action(
        body: Div,
        id: impl Into<ElementId>,
        disabled: bool,
        cx: &Context<Self>,
        handle: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let p = cx.theme().palette;
        let action = body.id(id);
        if disabled {
            return action.opacity(0.45);
        }
        action
            .focusable()
            .tab_index(0)
            .focus_ring_inset(cx)
            .cursor_pointer()
            .hover(move |row| row.bg(p.alias_interactive_bg_hover))
            .active(move |row| row.bg(p.alias_interactive_bg_active))
            .on_click(cx.listener(move |this, _, window, cx| handle(this, window, cx)))
    }

    fn edit_controls(&self, row: &Row, cx: &Context<Self>) -> Div {
        let Some(edit) = &self.editor else {
            return div();
        };
        let p = cx.theme().palette;
        let disabled = self.pending.is_some();
        let label = edit
            .preview
            .as_ref()
            .or(edit.draft.as_ref())
            .map(|binding| (self.describe)(binding))
            .unwrap_or_else(|| message(self.locale, "record").to_owned());
        let recorder = div()
            .id("shortcut-recorder")
            .track_focus(&self.recording_focus)
            .focusable()
            .tab_index(0)
            .focus_ring_inset(cx)
            .cursor_pointer()
            .min_w(px(96.))
            .h(px(26.))
            .px(px(14.))
            .rounded(px(10.))
            .border(px(0.5))
            .border_color(p.alias_border_l3)
            .bg(p.alias_bg_module_platform)
            .text_color(p.alias_label_secondary)
            .flex()
            .items_center()
            .justify_center()
            .child(truncated(label))
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, window, cx| {
                if this.recording_focus.is_focused(window)
                    && let Some(binding) = this.capture.up(event)
                {
                    cx.stop_propagation();
                    this.submit(Some(binding), cx);
                }
            }))
            .on_modifiers_changed(cx.listener(
                |this, event: &ModifiersChangedEvent, window, cx| {
                    if this.recording_focus.is_focused(window)
                        && let Some(binding) = this.capture.modifiers_changed(event.modifiers)
                    {
                        this.submit(Some(binding), cx);
                    }
                },
            ));
        let action = |id: &'static str| {
            div()
                .rounded(px(4.))
                .px(px(4.))
                .child(message(self.locale, id))
        };
        let mut controls = div().flex().gap(px(8.)).justify_end().child(Self::action(
            action("clear"),
            "clear-binding",
            disabled,
            cx,
            |this, _, cx| this.submit(None, cx),
        ));
        if row.modified {
            controls = controls.child(Self::action(
                action("reset"),
                "reset-binding",
                disabled,
                cx,
                |this, _, cx| {
                    let Some(editor) = &this.editor else {
                        return;
                    };
                    if editor.revision != this.snapshot.revision {
                        this.feedback = Some(Feedback::Copy("stale"));
                        cx.notify();
                        return;
                    }
                    this.send(
                        Write::Reset {
                            id: Some(editor.id.clone()),
                            revision: editor.revision,
                        },
                        cx,
                    );
                },
            ));
        }
        if let Some(Feedback::Copy("stale")) = self.feedback {
            controls = controls.child(Self::action(
                action("review"),
                "review-binding",
                disabled,
                cx,
                |this, _, cx| {
                    if let Some(editor) = &mut this.editor {
                        editor.revision = this.snapshot.revision;
                    }
                    this.feedback = None;
                    cx.notify();
                },
            ));
        }
        if edit.draft.is_some() {
            controls = controls.child(Self::action(
                action("retry-save"),
                "retry-binding",
                disabled,
                cx,
                |this, _, cx| {
                    let binding = this.editor.as_ref().and_then(|editor| editor.draft.clone());
                    this.submit(binding, cx);
                },
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .items_end()
            .text_size(px(12.))
            .text_color(p.alias_label_tertiary)
            .child(recorder)
            .child(message(self.locale, "record-help"))
            .child(controls)
    }

    fn rows(&self) -> impl Iterator<Item = (Group, Vec<&Row>)> {
        let query = self.reference.query.trim().to_lowercase();
        [
            Group::Application,
            Group::Input,
            Group::Menus,
            Group::Approval,
        ]
        .into_iter()
        .filter_map(move |group| {
            let mut rows: Vec<_> = self
                .snapshot
                .rows
                .iter()
                .filter(|row| {
                    if row.group != group {
                        return false;
                    }
                    let searchable =
                        format!("{} {} {}", row.label, row.id, row.keys.join(" ")).to_lowercase();
                    query
                        .split_whitespace()
                        .all(|term| searchable.contains(term))
                })
                .collect();
            rows.sort_by(|a, b| row_sort_key(&a.id).cmp(&row_sort_key(&b.id)));
            (!rows.is_empty()).then_some((group, rows))
        })
    }
}

impl Render for ReferenceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.reference.open {
            return div();
        }
        let theme = cx.theme();
        let p = theme.palette;
        let panel = div()
            .id("shortcut-reference")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .w(px(480.))
            .max_w_full()
            .h(px(600.))
            .max_h((window.viewport_size().height - px(108.)).max(px(0.)))
            .rounded(px(24.))
            .bg(p.alias_bg_base)
            .shadow(theme.elevation_panel(p.alias_border_l1))
            .text_color(p.alias_label_primary)
            .on_key_down(cx.listener(|this, key: &KeyDownEvent, window, cx| {
                if key.keystroke.key != "escape" || key.is_held {
                    return;
                }
                if this.reset.take().is_none() {
                    if this.editor.take().is_some() {
                        this.capture.reset();
                        this.focus_search(window, cx);
                    } else {
                        this.close(window, cx);
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .pt(px(16.))
                    .pl(px(24.))
                    .pr(px(14.))
                    .h(px(46.))
                    .flex_none()
                    .child(
                        div()
                            .text_size(px(16.))
                            .line_height(px(24.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(message(self.locale, "title")),
                    )
                    .child(Self::action(
                        div()
                            .size(px(28.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("close-outline").size(16.)),
                        "shortcut-close",
                        false,
                        cx,
                        Self::close,
                    )),
            )
            .children(self.search.as_ref().map(|(input, _)| {
                div().px(px(20.)).pt(px(14.)).pb(px(10.)).flex_none().child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(36.))
                        .px(px(14.))
                        .gap(px(8.))
                        .rounded(px(12.))
                        .border(px(0.5))
                        .border_color(p.alias_border_l2)
                        .bg(p.alias_markdown_code_block)
                        .child(icon("search-outline").size(14.))
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .flex_1()
                                .text_size(px(13.))
                                .child(input.clone()),
                        ),
                )
            }));
        let mut list = div()
            .id("shortcut-rows")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(16.))
            .pb(px(18.));
        let rows: Vec<_> = self.rows().collect();
        if rows.is_empty() {
            list = list.child(
                div()
                    .p(px(8.))
                    .text_color(p.alias_label_tertiary)
                    .child(message(self.locale, "empty")),
            );
        }
        for (group, rows) in rows {
            list = list.child(
                div()
                    .pt(px(18.))
                    .pb(px(4.))
                    .px(px(8.))
                    .text_size(px(12.))
                    .text_color(p.alias_label_tertiary)
                    .child(message(self.locale, group.key())),
            );
            for row in rows {
                let editing = self.editor.as_ref().is_some_and(|edit| edit.id == row.id);
                let id = row.id.clone();
                let item = div()
                    .min_h(px(42.))
                    .px(px(8.))
                    .py(px(8.))
                    .rounded(px(12.))
                    .flex()
                    .justify_between()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .child(truncated(row.label.clone()).flex_1())
                    .child(if editing {
                        self.edit_controls(row, cx)
                    } else {
                        div()
                            .flex()
                            .gap(px(4.))
                            .min_w_0()
                            .rounded(px(10.))
                            .px(px(12.))
                            .h(px(26.))
                            .items_center()
                            .bg(p.alias_bg_module_platform)
                            .text_color(p.alias_label_secondary)
                            .child(truncated(if row.keys.is_empty() {
                                message(self.locale, "unbound").to_owned()
                            } else {
                                row.keys.join(" ")
                            }))
                    });
                if row.editable && !editing {
                    list = list.child(Self::action(
                        item,
                        dsh_ui_prelude::gpui::SharedString::from(format!("shortcut-row:{id}")),
                        !self.snapshot.ready || self.pending.is_some(),
                        cx,
                        move |this, window, cx| this.start_edit(id.clone(), window, cx),
                    ));
                } else {
                    list = list.child(item);
                }
            }
        }
        let modified = self
            .snapshot
            .rows
            .iter()
            .filter(|row| row.editable && row.modified)
            .count();
        let feedback = self.feedback.as_ref().map(|feedback| match feedback {
            Feedback::Copy(key) => message(self.locale, key).to_owned(),
            Feedback::Conflict(ids) => message(self.locale, "conflict").replace(
                "{commands}",
                &ids.iter()
                    .map(|id| {
                        self.snapshot
                            .rows
                            .iter()
                            .find(|row| &row.id == id)
                            .map_or(id.as_str(), |row| &row.label)
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
        });
        let panel = panel
            .child(list)
            .children(feedback.map(|text| {
                truncated(text)
                    .px(px(24.))
                    .text_size(px(12.))
                    .text_color(p.alias_label_secondary)
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .min_h(px(52.))
                    .px(px(24.))
                    .border_t(px(0.5))
                    .border_color(p.alias_border_l2)
                    .text_size(px(12.))
                    .child(Self::action(
                        div()
                            .px(px(4.))
                            .py(px(6.))
                            .rounded(px(4.))
                            .child(message(self.locale, "reset-all")),
                        "shortcut-reset-all",
                        modified == 0 || !self.snapshot.ready || self.pending.is_some(),
                        cx,
                        |this, _, cx| {
                            this.reset = Some(this.snapshot.revision);
                            cx.notify();
                        },
                    ))
                    .child(
                        truncated(
                            message(self.locale, "modified-count")
                                .replace("{count}", &modified.to_string()),
                        )
                        .text_color(p.alias_label_tertiary),
                    ),
            );
        div().child(panel.when_some(self.reset, |panel, revision| {
            panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .px(px(24.))
                    .pb(px(12.))
                    .child(message(self.locale, "reset-title"))
                    .child(
                        div()
                            .text_size(px(12.))
                            .child(message(self.locale, "reset-description")),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(Self::action(
                                div()
                                    .px(px(8.))
                                    .py(px(4.))
                                    .rounded(px(8.))
                                    .child(message(self.locale, "cancel")),
                                "shortcut-reset-cancel",
                                self.pending.is_some(),
                                cx,
                                |this, _, cx| {
                                    this.reset = None;
                                    cx.notify();
                                },
                            ))
                            .child(Self::action(
                                div()
                                    .px(px(8.))
                                    .py(px(4.))
                                    .rounded(px(8.))
                                    .child(message(self.locale, "reset-all")),
                                "shortcut-reset-confirm",
                                self.pending.is_some(),
                                cx,
                                move |this, _, cx| {
                                    if revision == this.snapshot.revision {
                                        this.send(Write::Reset { id: None, revision }, cx);
                                    } else {
                                        this.reset = None;
                                        this.feedback = Some(Feedback::Copy("stale"));
                                        cx.notify();
                                    }
                                },
                            )),
                    ),
            )
        }))
    }
}

pub fn settings_row(locale: Locale, show: Rc<dyn Fn(&mut Window, &mut App)>, cx: &App) -> Div {
    let p = cx.theme().palette;
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .min_h(px(60.))
        .py(px(16.))
        .border_b(px(0.5))
        .border_color(p.alias_border_l2)
        .child(
            div()
                .min_w_0()
                .flex_1()
                .pr(px(48.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    truncated(message(locale, "settings"))
                        .text_size(px(14.))
                        .line_height(px(22.))
                        .text_color(p.alias_label_primary),
                )
                .child(
                    truncated(message(locale, "description"))
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(p.alias_label_tertiary),
                ),
        )
        .child(
            div()
                .id("settings-shortcuts")
                .focusable()
                .tab_index(0)
                .focus_ring_inset(cx)
                .cursor_pointer()
                .rounded(px(12.))
                .min_w(px(90.))
                .max_w(px(280.))
                .h(px(36.))
                .px(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .bg(p.alias_bg_module_platform)
                .text_color(p.alias_label_primary)
                .text_size(px(14.))
                .line_height(px(22.))
                .hover(move |button| button.bg(p.alias_interactive_bg_hover))
                .active(move |button| button.bg(p.alias_interactive_bg_active))
                .child(truncated(message(locale, "view")))
                .on_click(move |_, window, cx| show(window, cx)),
        )
}
