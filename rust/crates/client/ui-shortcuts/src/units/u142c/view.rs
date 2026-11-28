use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale, Palette,
    components::truncated,
    composer::{ComposerInput, ComposerInputEvent, Draft},
    gpui::{
        self, App, BoxShadow, Context, Div, ElementId, Entity, EventEmitter, FocusHandle,
        Focusable, FontWeight, KeyDownEvent, KeyUpEvent, ModifiersChangedEvent, Render, Stateful,
        Subscription, Window, div, point, prelude::*, px, rgba,
    },
    icon,
    metrics::radius,
};

use super::copy::interpolate;
use super::feedback::{Runtime, SaveResult, shortcut_failure, shortcut_read_failure};
use super::search::search_rows;
use super::{Capture, Chord, Group, KeyResolver, Platform, Row, Snapshot};

const TOAST_ENTER: Duration = Duration::from_millis(160);
const TOAST_HOLD: Duration = Duration::from_secs(3);
const TOAST_FADE: Duration = Duration::from_secs(1);
const CORE_GROUP_ORDER: [Group; 4] = [
    Group::Application,
    Group::Input,
    Group::Menus,
    Group::Approval,
];

/// One externally owned persistence operation emitted by the native view.
#[derive(Clone, Debug, PartialEq)]
pub enum Write {
    /// Replace one command's binding.
    Set {
        id: String,
        binding: Option<Chord>,
        revision: u64,
    },
    /// Restore one command's accepted/default binding.
    Reset { id: String, revision: u64 },
    /// Restore every command to its accepted/default binding.
    ResetAll { revision: u64 },
}

/// Event emitted whenever the user confirms a persistence mutation.
pub struct WriteEvent {
    pub write: Write,
}

type Validate = Rc<dyn Fn(&str, &Chord) -> (Option<&'static str>, Vec<String>)>;
type Describe = Rc<dyn Fn(&Chord) -> String>;
type RecordingHook = Rc<dyn Fn(bool)>;

#[derive(Clone, Debug, PartialEq)]
struct Edit {
    id: String,
    revision: u64,
    preview: Option<Chord>,
    draft: Option<Chord>,
    captured: bool,
    message: Option<String>,
    retry: Option<Chord>,
}

#[derive(Clone, Debug)]
struct Toast {
    text: String,
    error: bool,
    sequence: u64,
    shown_at: Instant,
}

fn cubic_progress(t: f32, ease: (f32, f32, f32, f32)) -> f32 {
    let (x1, y1, x2, y2) = ease;
    let x_at = |u: f32| {
        let v = 1.0 - u;
        3.0 * v * v * u * x1 + 3.0 * v * u * u * x2 + u * u * u
    };
    let y_at = |u: f32| {
        let v = 1.0 - u;
        3.0 * v * v * u * y1 + 3.0 * v * u * u * y2 + u * u * u
    };
    let mut lo = 0.0;
    let mut hi = 1.0;
    let mut u = t;
    for _ in 0..20 {
        u = (lo + hi) * 0.5;
        if x_at(u) < t {
            lo = u;
        } else {
            hi = u;
        }
    }
    y_at(u)
}

fn interpolated(locale: Locale, key: &str, values: &[(&str, &str)]) -> String {
    interpolate(super::copy::message(locale, key), values)
}

fn keycaps(keys: &[String]) -> Div {
    let mut out = div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(3.))
        .text_size(px(12.))
        .line_height(px(16.))
        .whitespace_nowrap();
    for key in keys {
        out = out.child(key.clone());
    }
    out
}

/// Native shortcut reference/editor surface.
pub struct ReferenceView {
    pub(crate) reference: super::Reference,
    pub(crate) capture: Capture,
    snapshot: Snapshot,
    locale: Locale,
    runtime: Runtime,
    platform: Platform,
    resolver: KeyResolver,
    input: Entity<ComposerInput>,
    focus: FocusHandle,
    input_focus: FocusHandle,
    recording_focus: FocusHandle,
    editor: Option<Edit>,
    reset_revision: Option<u64>,
    pending: Option<Write>,
    toast: Option<Toast>,
    toast_sequence: u64,
    toast_task: Option<gpui::Task<()>>,
    describe: Describe,
    validate: Validate,
    recording_hook: Option<RecordingHook>,
    recording_active: bool,
    native_ready: bool,
    _subscription: Option<Subscription>,
    _recording_blur: Option<Subscription>,
}

impl EventEmitter<WriteEvent> for ReferenceView {}

impl ReferenceView {
    /// Create the desktop/native shortcut surface.
    pub fn new(
        locale: Locale,
        platform: Platform,
        resolver: KeyResolver,
        describe: Describe,
        validate: Validate,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::for_runtime(
            Runtime::Desktop,
            locale,
            platform,
            resolver,
            describe,
            validate,
            cx,
        )
    }

    /// Create the surface for an explicit host runtime. Native desktop is the product path;
    /// web is retained because the oracle exposes the same component there.
    pub fn for_runtime(
        runtime: Runtime,
        locale: Locale,
        platform: Platform,
        resolver: KeyResolver,
        describe: Describe,
        validate: Validate,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            ComposerInput::new(Draft::new(""), super::copy::message(locale, "search"), cx)
        });
        let input_focus = input.read(cx).focus_handle(cx);
        let subscription = cx.subscribe(&input, |this, input, event: &ComposerInputEvent, cx| {
            if matches!(event, ComposerInputEvent::DraftChanged) {
                let query = input.read(cx).draft().text().to_owned();
                this.reference.search(query);
                cx.notify();
            }
        });
        Self {
            reference: super::Reference::new(),
            capture: Capture::for_runtime(runtime, platform, resolver.clone()),
            snapshot: Snapshot::default(),
            locale,
            runtime,
            platform,
            resolver,
            input,
            focus: cx.focus_handle(),
            input_focus,
            recording_focus: cx.focus_handle(),
            editor: None,
            reset_revision: None,
            pending: None,
            toast: None,
            toast_sequence: 0,
            toast_task: None,
            describe,
            validate,
            recording_hook: None,
            recording_active: false,
            native_ready: runtime == Runtime::Web,
            _subscription: Some(subscription),
            _recording_blur: None,
        }
    }

    /// Install the host's asynchronous recording lifecycle hook. The host must call
    /// [`Self::recording_acknowledged`] when its promise settles.
    pub fn set_recording_hook(&mut self, hook: RecordingHook) {
        self.recording_hook = Some(hook);
    }

    /// Report the result of the host's `recording(active)` operation.
    pub fn recording_acknowledged(
        &mut self,
        success: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.recording_active {
            return;
        }
        self.native_ready = success;
        if success {
            window.focus(&self.recording_focus);
        } else {
            self.report_editor(
                super::copy::message(self.locale, "native-failed").to_owned(),
                cx,
            );
        }
        cx.notify();
    }

    /// Open the reference and request initial search focus.
    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reference.open();
        if self.snapshot.status == super::ConfigStatus::Unreadable {
            let message =
                shortcut_read_failure(self.snapshot.config_state(), self.runtime, self.locale);
            self.notify(message, true, cx);
        }
        if self._recording_blur.is_none() {
            let recording_focus = self.recording_focus.clone();
            self._recording_blur = Some(cx.on_blur(&recording_focus, window, |this, _, cx| {
                this.capture.reset();
                if this.capture.desktop_chords()
                    && let Some(editor) = &mut this.editor
                {
                    editor.preview = None;
                    editor.captured = false;
                }
                cx.notify();
            }));
        }
        window.focus(&self.input_focus);
        cx.notify();
    }

    /// Replace the externally projected document/catalog state.
    pub fn project(
        &mut self,
        snapshot: Snapshot,
        locale: Locale,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let became_unreadable = snapshot.status == super::ConfigStatus::Unreadable
            && self.snapshot.status != super::ConfigStatus::Unreadable;
        self.locale = locale;
        self.snapshot = snapshot;
        if became_unreadable && self.reference.opened() {
            let message =
                shortcut_read_failure(self.snapshot.config_state(), self.runtime, self.locale);
            self.notify(message, true, cx);
        }
        self.input.update(cx, |input, cx| {
            input.set_placeholder(super::copy::message(locale, "search"), cx)
        });
        window.refresh();
        cx.notify();
    }

    /// Resolve a write returned by the owning persistence service.
    pub fn settle(
        &mut self,
        write: &Write,
        result: SaveResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending.as_ref() != Some(write) {
            return;
        }
        self.pending = None;
        let reset_all = matches!(write, Write::ResetAll { .. });
        if result == SaveResult::Saved {
            let key = if reset_all { "reset-saved" } else { "saved" };
            self.notify(super::copy::message(self.locale, key).to_owned(), false, cx);
            if reset_all {
                self.reset_revision = None;
            } else {
                self.close_editor_state();
                self.stop_recording();
                window.focus(&self.focus);
            }
            cx.notify();
            return;
        }

        let rows = self.label_pairs();
        let key = if reset_all && result == SaveResult::WriteFailed {
            "reset-failed"
        } else {
            ""
        };
        let message = if key.is_empty() {
            shortcut_failure(&result, &rows, self.locale, self.runtime)
        } else {
            super::copy::message(self.locale, key).to_owned()
        };
        self.notify(message.clone(), true, cx);
        if let Some(editor) = &mut self.editor {
            editor.message = Some(message);
            editor.retry = match write {
                Write::Set {
                    binding: Some(binding),
                    ..
                } => Some(binding.clone()),
                _ => None,
            };
        }
        if reset_all && result == SaveResult::Stale {
            self.reset_revision = None;
        }
        cx.notify();
    }

    fn label_pairs(&self) -> Vec<(String, String)> {
        self.snapshot
            .rows
            .iter()
            .map(|row| (row.id.clone(), row.label.clone()))
            .collect()
    }

    fn set_recording_active(&mut self, active: bool) {
        if self.recording_active == active {
            return;
        }
        self.recording_active = active;
        if active {
            self.native_ready = self.runtime == Runtime::Web || self.recording_hook.is_none();
        }
        if let Some(hook) = &self.recording_hook {
            hook(active);
        }
    }

    fn stop_recording(&mut self) {
        self.set_recording_active(false);
    }

    fn close_editor_state(&mut self) {
        self.editor = None;
        self.capture = Capture::for_runtime(self.runtime, self.platform, self.resolver.clone());
    }

    fn start_edit(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some()
            || self.reset_revision.is_some()
            || self.snapshot.status != super::ConfigStatus::Ready
        {
            return;
        }
        let Some(row) = self
            .snapshot
            .rows
            .iter()
            .find(|row| row.id == id && row.editable)
        else {
            return;
        };
        let row_id = row.id.clone();
        if self.editor.is_some() {
            self.stop_recording();
        }
        self.editor = Some(Edit {
            id: row_id,
            revision: self.snapshot.revision,
            preview: None,
            draft: None,
            captured: false,
            message: None,
            retry: None,
        });
        self.capture = Capture::for_runtime(self.runtime, self.platform, self.resolver.clone());
        self.set_recording_active(true);
        if self.native_ready {
            window.focus(&self.recording_focus);
        }
        cx.notify();
    }

    fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_none() {
            return;
        }
        self.close_editor_state();
        self.stop_recording();
        window.focus(&self.focus);
        cx.notify();
    }

    fn close_reference(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        if self.reset_revision.take().is_some() {
            cx.notify();
            return;
        }
        if self.editor.is_some() {
            self.close_editor(window, cx);
            return;
        }
        self.reference.close();
        self.input
            .update(cx, |input, cx| input.set_draft(Draft::new(""), cx));
        cx.notify();
    }

    fn report_editor(&mut self, message: String, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.editor {
            editor.message = Some(message.clone());
        }
        self.notify(message, true, cx);
    }

    fn conflict_message(&self, conflicts: &[String]) -> String {
        let labels = conflicts
            .iter()
            .map(|id| {
                self.snapshot
                    .rows
                    .iter()
                    .find(|row| &row.id == id)
                    .map_or(id.as_str(), |row| row.label.as_str())
            })
            .collect::<Vec<_>>()
            .join(", ");
        interpolated(self.locale, "conflict", &[("commands", labels.as_str())])
    }

    fn not_ready_message(&self) -> String {
        if self.snapshot.status == super::ConfigStatus::Loading {
            super::copy::message(self.locale, "not-ready").to_owned()
        } else {
            shortcut_read_failure(self.snapshot.config_state(), self.runtime, self.locale)
        }
    }

    fn submit(&mut self, binding: Chord, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        let Some(edit) = self.editor.clone() else {
            return;
        };
        if let Some(editor) = &mut self.editor {
            editor.preview = None;
            editor.draft = Some(binding.clone());
            editor.captured = true;
            editor.message = None;
            editor.retry = None;
        }
        let (issue, conflicts) = (self.validate)(&edit.id, &binding);
        match super::review(
            &edit.id,
            edit.revision,
            self.snapshot.revision,
            self.snapshot.ready(),
            issue,
            conflicts,
        ) {
            super::Review::Issue(issue) => {
                self.report_editor(super::copy::message(self.locale, issue).to_owned(), cx)
            }
            super::Review::Conflict(conflicts) => {
                let message = self.conflict_message(&conflicts);
                self.report_editor(message, cx);
            }
            super::Review::Save { .. } => self.send(
                Write::Set {
                    id: edit.id,
                    binding: Some(binding),
                    revision: edit.revision,
                },
                cx,
            ),
            super::Review::Stale => {
                if let Some(editor) = &mut self.editor {
                    editor.retry = Some(binding.clone());
                }
                self.report_editor(super::copy::message(self.locale, "stale").to_owned(), cx)
            }
            super::Review::NotReady => {
                let message = self.not_ready_message();
                self.report_editor(message, cx);
            }
        }
    }

    fn save_reset(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        let Some(edit) = &self.editor else {
            return;
        };
        if edit.id != id {
            return;
        }
        self.send(
            Write::Reset {
                id: id.to_owned(),
                revision: edit.revision,
            },
            cx,
        );
    }

    fn save_clear(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        let Some(edit) = &self.editor else {
            return;
        };
        if edit.id != id || !self.row_has_binding(id) {
            return;
        }
        self.send(
            Write::Set {
                id: id.to_owned(),
                binding: None,
                revision: edit.revision,
            },
            cx,
        );
    }

    fn row_has_binding(&self, id: &str) -> bool {
        self.snapshot
            .rows
            .iter()
            .find(|row| row.id == id)
            .is_some_and(|row| row.has_binding)
    }

    fn send(&mut self, write: Write, cx: &mut Context<Self>) {
        self.pending = Some(write.clone());
        if let Some(editor) = &mut self.editor {
            editor.message = None;
        }
        cx.emit(WriteEvent { write });
        cx.notify();
    }

    fn ask_reset_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some()
            || self.snapshot.status != super::ConfigStatus::Ready
            || self.snapshot.modified_count == 0
        {
            return;
        }
        if self.editor.is_some() {
            self.close_editor_state();
            self.stop_recording();
        }
        self.reset_revision = Some(self.snapshot.revision);
        window.focus(&self.focus);
        cx.notify();
    }

    fn confirm_reset_all(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        let Some(revision) = self.reset_revision.take() else {
            return;
        };
        self.send(Write::ResetAll { revision }, cx);
    }

    fn notify(&mut self, text: String, error: bool, cx: &mut Context<Self>) {
        if error
            && self
                .toast
                .as_ref()
                .is_some_and(|toast| toast.error && toast.text == text)
        {
            return;
        }
        self.toast_sequence += 1;
        let sequence = self.toast_sequence;
        self.toast = Some(Toast {
            text,
            error,
            sequence,
            shown_at: Instant::now(),
        });
        let fade_start = cx.background_executor().timer(TOAST_HOLD);
        let finish = cx.background_executor().timer(TOAST_HOLD + TOAST_FADE);
        self.toast_task = Some(cx.spawn(async move |this, cx| {
            fade_start.await;
            let _ = this.update(cx, |this, cx| {
                if this
                    .toast
                    .as_ref()
                    .is_some_and(|toast| toast.sequence == sequence)
                {
                    cx.notify();
                }
            });
            finish.await;
            let _ = this.update(cx, |this, cx| {
                if this
                    .toast
                    .as_ref()
                    .is_some_and(|toast| toast.sequence == sequence)
                {
                    this.toast = None;
                    this.toast_task = None;
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            cx.stop_propagation();
            return;
        }
        if !self.recording_focus.is_focused(window) {
            return;
        }
        match self.capture.down(event, true, self.pending.is_some()) {
            super::Down::Pass => {}
            super::Down::Consume => cx.stop_propagation(),
            super::Down::Preview(chord) => {
                if let Some(editor) = &mut self.editor {
                    editor.preview = Some(chord);
                    editor.captured = self.capture.desktop_chords();
                    editor.message = None;
                    editor.retry = None;
                }
                cx.notify();
                cx.stop_propagation();
            }
            super::Down::Clear => {
                if let Some(editor) = &mut self.editor {
                    editor.preview = None;
                    editor.captured = false;
                }
                cx.notify();
                cx.stop_propagation();
            }
            super::Down::TooManyKeys => {
                if let Some(editor) = &mut self.editor {
                    editor.preview = None;
                    editor.captured = false;
                }
                self.report_editor(
                    super::copy::message(self.locale, "too-many-keys").to_owned(),
                    cx,
                );
                cx.stop_propagation();
            }
            super::Down::Unsupported => {
                if let Some(editor) = &mut self.editor {
                    editor.preview = None;
                    editor.captured = false;
                }
                self.report_editor(
                    super::copy::message(self.locale, "unsupported-key").to_owned(),
                    cx,
                );
                cx.stop_propagation();
            }
            super::Down::Close => {
                self.close_editor(window, cx);
                cx.stop_propagation();
            }
        }
    }

    fn key_up(&mut self, event: &KeyUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.recording_focus.is_focused(window) {
            return;
        }
        if let Some(chord) = self.capture.up(event) {
            self.submit(chord, cx);
        }
        cx.stop_propagation();
    }

    fn modifiers(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.recording_focus.is_focused(window) {
            return;
        }
        if let Some(chord) = self.capture.modifiers_changed(event.modifiers) {
            self.submit(chord, cx);
        }
        cx.stop_propagation();
    }

    fn ordered_rows(&self) -> Vec<usize> {
        search_rows(&self.snapshot.rows, self.reference.query())
    }

    fn edit_controls(&self, edit: &Edit, row: &Row, cx: &mut Context<Self>) -> Div {
        let p = cx.theme().palette;
        let id = edit.id.clone();
        let readonly = self.pending.is_some()
            || edit.revision != self.snapshot.revision
            || self.snapshot.status != super::ConfigStatus::Ready;
        let recorder_text = if edit.message.is_none() && edit.captured {
            edit.preview
                .as_ref()
                .or(edit.draft.as_ref())
                .map(|binding| (self.describe)(binding))
        } else {
            None
        };
        let border = if edit.message.is_some() {
            p.alias_state_error_primary
        } else {
            p.alias_border_l4
        };
        let mut controls = div()
            .w_full()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(8.));
        controls = controls.child(Self::inline_button(
            "shortcut-reset",
            super::copy::message(self.locale, "reset"),
            readonly,
            cx.listener(move |this, _, _, cx| this.save_reset(&id.clone(), cx)),
        ));
        if row.has_binding {
            let clear_id = edit.id.clone();
            controls = controls.child(Self::inline_button(
                "shortcut-clear",
                super::copy::message(self.locale, "clear"),
                readonly,
                cx.listener(move |this, _, _, cx| this.save_clear(&clear_id.clone(), cx)),
            ));
        }
        let recording_label = recorder_text
            .clone()
            .unwrap_or_else(|| super::copy::message(self.locale, "record").to_owned());
        let mut recorder = div()
            .id("shortcut-recorder")
            .track_focus(&self.recording_focus)
            .min_w(px(96.))
            .h(px(26.))
            .px(px(14.))
            .py(px(3.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(radius::MD))
            .border(px(0.5))
            .border_color(border)
            .bg(p.alias_bg_layer_2)
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(if recorder_text.is_some() {
                p.alias_label_primary
            } else {
                p.alias_label_tertiary
            })
            .focus_ring(cx)
            .child(truncated(recording_label));
        if self.native_ready && !self.pending.is_some() {
            recorder = recorder
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.pending.is_none() {
                        this.capture.reset();
                        if let Some(editor) = &mut this.editor {
                            editor.preview = None;
                            editor.captured = false;
                            editor.message = None;
                            editor.retry = None;
                        }
                        cx.notify();
                    }
                }));
        }
        if !self.native_ready {
            recorder = recorder.opacity(0.4);
        }
        controls.child(recorder)
    }

    fn inline_button(
        id: impl Into<ElementId>,
        label: &'static str,
        disabled: bool,
        listener: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        let mut button = div()
            .id(id)
            .px(px(10.))
            .h(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(radius::SM))
            .text_size(px(12.))
            .line_height(px(18.));
        if disabled {
            button = button.opacity(0.4);
        } else {
            button = button.cursor_pointer().on_click(listener);
        }
        button.child(label)
    }

    fn render_edit_panel(&self, edit: &Edit, row: &Row, cx: &mut Context<Self>) -> Div {
        let p = cx.theme().palette;
        let mut panel = div()
            .mt(px(8.))
            .w_full()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(6.));
        if edit.revision != self.snapshot.revision {
            let review = div()
                .w_full()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.))
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(p.alias_state_warn_label)
                .child(super::copy::message(self.locale, "stale"))
                .child(Self::inline_button(
                    "shortcut-review",
                    super::copy::message(self.locale, "review"),
                    self.pending.is_some(),
                    cx.listener(|this, _, _, cx| {
                        if let Some(editor) = &mut this.editor {
                            editor.revision = this.snapshot.revision;
                            editor.message = None;
                        }
                        cx.notify();
                    }),
                ));
            panel = panel.child(review);
        }
        panel = panel.child(self.edit_controls(edit, row, cx));
        if let Some(retry) = edit.retry.clone()
            && edit.revision == self.snapshot.revision
        {
            let disabled =
                self.pending.is_some() || self.snapshot.status != super::ConfigStatus::Ready;
            panel = panel.child(Self::inline_button(
                "shortcut-retry-save",
                super::copy::message(self.locale, "retry-save"),
                disabled,
                cx.listener(move |this, _, _, cx| this.submit(retry.clone(), cx)),
            ));
        }
        panel
    }

    fn render_row(&self, index: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let row = &self.snapshot.rows[index];
        let p = cx.theme().palette;
        let editing = self.editor.as_ref().is_some_and(|edit| edit.id == row.id);
        let mut frame = div()
            .id(("shortcut-row", index))
            .relative()
            .w_full()
            .min_h(px(42.))
            .px(px(8.))
            .py(px(8.))
            .rounded(px(radius::MD))
            .flex()
            .items_center()
            .justify_between()
            .group("shortcut-row".to_owned());
        if row.editable {
            frame = frame
                .cursor_pointer()
                .hover(|style| style.bg(p.alias_interactive_bg_hover))
                .active(|style| style.bg(p.alias_interactive_bg_active));
        }
        let label_id = row.id.clone();
        let mut label = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                truncated(row.label.clone())
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .text_color(if row.editable {
                        p.alias_label_primary
                    } else {
                        p.alias_label_secondary
                    }),
            );
        if row.modified {
            label = label.child(
                div()
                    .size(px(6.))
                    .flex_none()
                    .rounded_full()
                    .bg(p.alias_state_warn_primary),
            );
        }
        frame = frame.child(label);
        if editing {
            if let Some(edit) = &self.editor {
                frame = frame.child(self.render_edit_panel(edit, row, cx));
            }
        } else {
            let keys_view = if !row.editable {
                div()
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .text_color(p.alias_label_tertiary)
                    .child(keycaps(&row.keys))
            } else if row.keys.is_empty() {
                div()
                    .h(px(26.))
                    .px(px(16.))
                    .py(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.))
                    .bg(p.alias_bg_module_platform)
                    .text_size(px(12.))
                    .line_height(px(14.))
                    .whitespace_nowrap()
                    .text_color(p.alias_label_tertiary)
                    .child(super::copy::message(self.locale, "unbound"))
            } else {
                div()
                    .h(px(26.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.))
                    .bg(p.alias_bg_module_platform)
                    .text_color(p.alias_label_secondary)
                    .child(keycaps(&row.keys))
            };
            let mut right = div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(keys_view);
            if row.editable {
                let edit_id = row.id.clone();
                let button = div()
                    .id(("shortcut-edit-button", index))
                    .w(px(20.))
                    .h(px(26.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(0.)
                    .group_hover("shortcut-row", |button| button.opacity(1.))
                    .text_color(p.alias_label_tertiary)
                    .child(icon("edit-outline").size(12.));
                right = right.child(button);
                frame = frame.on_click(cx.listener(move |this, _, window, cx| {
                    this.start_edit(&edit_id.clone(), window, cx)
                }));
            }
            frame = frame.child(right);
        }
        let _ = label_id;
        frame
    }

    fn render_section(&self, group: Group, indexes: &[usize], cx: &mut Context<Self>) -> Div {
        let key = match group {
            Group::Application => "application",
            Group::Input => "input",
            Group::Approval => "approval",
            Group::Menus => "menus",
        };
        let mut section = div().w_full().flex().flex_col();
        if group != Group::Application {
            section = section.child(
                div()
                    .mx(px(8.))
                    .mt(px(18.))
                    .mb(px(4.))
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(cx.theme().palette.alias_label_tertiary)
                    .child(super::copy::message(self.locale, key)),
            );
        }
        for index in indexes {
            section = section.child(self.render_row(*index, cx));
        }
        section
    }

    fn render_confirmation(&self, cx: &mut Context<Self>) -> Div {
        let p = cx.theme().palette;
        let mask = div()
            .id("shortcut-reset-mask")
            .absolute()
            .inset_0()
            .bg(p.alias_bg_mask_1)
            .on_click(cx.listener(|this, _, window, cx| {
                if this.pending.is_none() {
                    this.reset_revision = None;
                    window.focus(&this.focus);
                    cx.notify();
                }
            }));
        let shadow = |y: f32, blur: f32, alpha: u32| BoxShadow {
            color: rgba(alpha).into(),
            offset: point(px(0.0), px(y)),
            blur_radius: px(blur),
            spread_radius: px(0.0),
        };
        let panel = div()
            .id("shortcut-reset-dialog")
            .track_focus(&self.focus)
            .relative()
            .w(px(380.))
            .max_w_full()
            .pb(px(24.))
            .rounded(px(radius::PANEL))
            .bg(p.alias_bg_layer_2)
            .border(px(0.5))
            .border_color(p.alias_border_l4)
            .shadow(vec![
                shadow(0.0, 1.0, 0x00000033),
                shadow(0.0, 4.0, 0x00000005),
                shadow(12.0, 32.0, 0x00000014),
            ])
            .occlude()
            .child(
                div()
                    .pt(px(22.))
                    .px(px(24.))
                    .text_size(px(16.))
                    .line_height(px(24.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(super::copy::message(self.locale, "reset-title")),
            )
            .child(
                div()
                    .mt(px(6.))
                    .px(px(24.))
                    .text_size(px(14.))
                    .line_height(px(22.))
                    .text_color(p.alias_label_secondary)
                    .child(super::copy::message(self.locale, "reset-description")),
            )
            .child(
                div()
                    .mt(px(20.))
                    .px(px(24.))
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        div()
                            .id("shortcut-reset-cancel")
                            .h(px(36.))
                            .px(px(14.))
                            .flex()
                            .items_center()
                            .rounded(px(radius::MD))
                            .text_size(px(14.))
                            .line_height(px(22.))
                            .cursor_pointer()
                            .hover(|style| style.bg(p.alias_interactive_bg_hover))
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.pending.is_none() {
                                    this.reset_revision = None;
                                    window.focus(&this.focus);
                                    cx.notify();
                                }
                            }))
                            .child(super::copy::message(self.locale, "cancel")),
                    )
                    .child({
                        let disabled = self.pending.is_some()
                            || self.snapshot.status != super::ConfigStatus::Ready;
                        let mut confirm = div()
                            .id("shortcut-reset-confirm")
                            .h(px(36.))
                            .px(px(14.))
                            .flex()
                            .items_center()
                            .rounded(px(radius::MD))
                            .bg(p.alias_button_primary_fill)
                            .text_color(p.alias_label_primary_foreground)
                            .text_size(px(14.))
                            .line_height(px(22.));
                        if disabled {
                            confirm = confirm.opacity(0.4);
                        } else {
                            confirm = confirm
                                .cursor_pointer()
                                .hover(|style| style.bg(p.alias_button_primary_hover))
                                .on_click(cx.listener(|this, _, _, cx| this.confirm_reset_all(cx)));
                        }
                        confirm.child(super::copy::message(self.locale, "reset"))
                    }),
            );
        div()
            .absolute()
            .inset_0()
            .px(px(24.))
            .py(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .child(mask)
            .child(panel)
    }

    fn render_modal(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = cx.theme().palette;
        let viewport = window.viewport_size();
        let max_height = (f32::from(viewport.height) - 108.0).max(0.0);
        let shadow = |x: f32, y: f32, blur: f32, alpha: u32| BoxShadow {
            color: rgba(alpha).into(),
            offset: point(px(x), px(y)),
            blur_radius: px(blur),
            spread_radius: px(0.0),
        };
        let query_empty = self.reference.query().trim().is_empty();
        let input_focus = self.input_focus.clone();
        let mut search_input = div()
            .id("shortcut-search-input")
            .track_focus(&self.input_focus)
            .h(px(36.))
            .w_full()
            .rounded(px(radius::MD))
            .bg(p.alias_markdown_code_block)
            .border(px(0.5))
            .border_color(p.alias_border_l2)
            .px(px(14.))
            .py(px(8.))
            .flex()
            .items_center()
            .text_size(px(13.))
            .line_height(px(18.))
            .focus_ring(cx)
            .child(
                div()
                    .flex_none()
                    .text_color(p.alias_label_tertiary)
                    .child(icon("search-outline").size(14.)),
            )
            .child(self.input.clone())
            .on_click(cx.listener(move |_, _, window, _| window.focus(&input_focus)));
        if !query_empty {
            search_input = search_input.child(
                div()
                    .id("shortcut-clear-search")
                    .size(px(16.))
                    .ml(px(6.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border(px(0.5))
                    .border_color(p.alias_label_tertiary)
                    .cursor_pointer()
                    .text_color(p.alias_label_secondary)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.reference.search("");
                        this.input
                            .update(cx, |input, cx| input.set_draft(Draft::new(""), cx));
                        window.focus(&this.input_focus);
                        cx.notify();
                    }))
                    .child(icon("close-outline").size(10.)),
            );
        }

        let ordered = self.ordered_rows();
        let mut list = div()
            .id("shortcut-list")
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(16.))
            .pb(px(18.))
            .flex()
            .flex_col()
            .overflow_y_scroll();
        for group in CORE_GROUP_ORDER {
            let indexes = ordered
                .iter()
                .copied()
                .filter(|index| self.snapshot.rows[*index].group == group)
                .collect::<Vec<_>>();
            if !indexes.is_empty() {
                list = list.child(self.render_section(group, &indexes, cx));
            }
        }
        if ordered.is_empty() {
            list = list.child(
                div()
                    .my(px(6.))
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(p.alias_label_tertiary)
                    .child(super::copy::message(self.locale, "empty")),
            );
        }

        let close_button = div()
            .id("shortcut-close")
            .absolute()
            .top(px(20.))
            .right(px(14.))
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(28.))
            .cursor_pointer()
            .text_color(p.alias_label_primary)
            .hover(|style| style.bg(p.alias_interactive_bg_hover))
            .on_click(cx.listener(|this, _, window, cx| this.close_reference(window, cx)))
            .child(icon("close-outline").size(14.));

        let reset_disabled = self.pending.is_some()
            || self.snapshot.status != super::ConfigStatus::Ready
            || self.snapshot.modified_count == 0;
        let mut reset = div()
            .id("shortcut-reset-all")
            .h(px(28.))
            .py(px(6.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(4.))
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(p.alias_label_secondary)
            .child(icon("refresh-outline").size(12.))
            .child(super::copy::message(self.locale, "reset-all"));
        if reset_disabled {
            reset = reset.opacity(0.45);
        } else {
            reset = reset
                .cursor_pointer()
                .on_click(cx.listener(|this, _, window, cx| this.ask_reset_all(window, cx)));
        }
        let mut footer_right = div()
            .flex()
            .items_center()
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(p.alias_label_tertiary);
        if self.snapshot.modified_count > 0 {
            footer_right = footer_right.child(interpolated(
                self.locale,
                "modified-count",
                &[("count", self.snapshot.modified_count.to_string().as_str())],
            ));
        }

        let panel = div()
            .id("shortcut-reference-dialog")
            .track_focus(&self.focus)
            .focusable()
            .on_key_down(cx.listener(Self::panel_key_down))
            .relative()
            .mt(px(30.))
            .w(px(480.))
            .max_w_full()
            .h(px(600.))
            .max_h(px(max_height))
            .rounded(px(24.))
            .bg(p.alias_bg_layer_2)
            .shadow(vec![
                shadow(0.0, 0.0, 1.0, 0x00000033),
                shadow(0.0, 0.0, 4.0, 0x00000005),
                shadow(0.0, 12.0, 32.0, 0x00000014),
            ])
            .flex()
            .flex_col()
            .overflow_hidden()
            .occlude()
            .child(
                div()
                    .relative()
                    .flex_none()
                    .h(px(46.))
                    .pt(px(22.))
                    .pl(px(24.))
                    .pr(px(54.))
                    .text_size(px(16.))
                    .line_height(px(24.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(super::copy::message(self.locale, "title"))
                    .child(close_button),
            )
            .child(
                div()
                    .flex_none()
                    .h(px(60.))
                    .px(px(20.))
                    .pt(px(14.))
                    .pb(px(10.))
                    .child(search_input),
            )
            .child(list)
            .child(
                div()
                    .flex_none()
                    .min_h(px(52.))
                    .px(px(24.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_t(px(0.5))
                    .border_color(p.alias_border_l2)
                    .child(reset)
                    .child(footer_right),
            );

        let mask = div()
            .id("shortcut-reference-mask")
            .absolute()
            .inset_0()
            .bg(p.alias_bg_mask_1)
            .on_click(cx.listener(|this, _, window, cx| this.close_reference(window, cx)));
        div()
            .absolute()
            .inset_0()
            .px(px(24.))
            .py(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .child(mask)
            .child(panel)
    }

    fn panel_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "escape" {
            self.close_reference(window, cx);
            cx.stop_propagation();
        }
    }

    fn render_toast(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let toast = self.toast.as_ref()?;
        let elapsed = toast.shown_at.elapsed();
        let entering = elapsed < TOAST_ENTER;
        let fading = elapsed >= TOAST_HOLD;
        let progress = if entering {
            cubic_progress(
                elapsed.as_secs_f32() / TOAST_ENTER.as_secs_f32(),
                (0.0, 0.0, 0.2, 1.0),
            )
        } else if fading {
            1.0 - cubic_progress(
                ((elapsed - TOAST_HOLD).as_secs_f32() / TOAST_FADE.as_secs_f32()).min(1.0),
                (0.4, 0.0, 0.2, 1.0),
            )
        } else {
            1.0
        };
        let enter_translate = if entering {
            -6.0 * (1.0 - progress)
        } else {
            0.0
        };
        let p = cx.theme().palette;
        let (icon_name, color) = if toast.error {
            ("warning-outline", p.alias_state_warn_secondary)
        } else {
            ("check-circle-outline", p.alias_state_success_secondary)
        };
        let pill = div()
            .px(px(16.))
            .py(px(12.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(radius::LG))
            .bg(p.alias_toast_bg)
            .text_color(p.alias_toast_label)
            .text_size(px(14.))
            .line_height(px(22.))
            .opacity(progress)
            .child(icon(icon_name).size(16.).color(color))
            .child(toast.text.clone());
        Some(
            div()
                .id(("shortcut-toast", toast.sequence as usize))
                .absolute()
                .top(px(40. + enter_translate))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(pill),
        )
    }
}

impl Focusable for ReferenceView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ReferenceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .id("shortcut-reference-root")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(Self::key_up))
            .on_modifiers_changed(cx.listener(Self::modifiers));
        if self.reference.opened() || self.toast.is_some() {
            root = root.size_full();
        }
        if self.reference.opened() {
            root = root.child(self.render_modal(window, cx));
            if self.reset_revision.is_some() {
                root = root.child(self.render_confirmation(cx));
            }
        }
        if let Some(toast) = self.render_toast(cx) {
            root = root.child(gpui::deferred(toast).with_priority(1100));
        }
        root
    }
}

/// Settings-row adapter mirroring the General Settings entry. Shortcut keys are
/// accepted for the host tooltip/accessibility projection; the row itself shows
/// only the localized view action, exactly as the web component does.
pub fn settings_row<'a>(
    title: &'static str,
    description: &'static str,
    view: &'static str,
    keys: &'a [String],
    palette: Palette,
    on_open: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let _shortcut_keys = keys;
    div()
        .id(title)
        .min_h(px(60.))
        .w_full()
        .py(px(16.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .border_b(px(0.5))
        .border_color(palette.alias_border_l2)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .pr(px(48.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(truncated(title).text_size(px(14.)).line_height(px(22.)))
                .child(
                    truncated(description)
                        .text_color(palette.alias_label_tertiary)
                        .text_size(px(12.))
                        .line_height(px(18.)),
                ),
        )
        .child(
            div()
                .id("shortcut-settings-view")
                .h(px(36.))
                .min_w(px(90.))
                .max_w(px(280.))
                .px(px(14.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(radius::MD))
                .bg(palette.alias_bg_module_platform)
                .text_color(palette.alias_label_primary)
                .text_size(px(14.))
                .line_height(px(22.))
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(move |style| style.bg(palette.alias_interactive_bg_hover))
                .on_click(move |event, window, cx| on_open(event, window, cx))
                .child(truncated(view)),
        )
}
