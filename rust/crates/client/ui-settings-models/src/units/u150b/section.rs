//! The Models settings section, ported from `ModelsSection.tsx`.
//!
//! Rows joined from the configurable directory, settings namespaces, and
//! credential states, with one editor card at a time. The add flow is one card
//! behind one button with a mode switch between adopting a dormant directory
//! provider and declaring a custom model API. Panels retain their native
//! editor entities while the card is open, so switching modes discards neither
//! draft. Snapshots arrive through [`ModelsSection::update_snapshot`]; the
//! integrator forwards store publications (see the unit README note in
//! `mod.rs`).

use std::{collections::HashMap, rc::Rc, sync::Arc};

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, div,
    gpui::prelude::*,
    gpui::{
        self, AnyView, App, Context, Div, Entity, FocusHandle, FontWeight, KeyDownEvent,
        MouseButton, Render, Stateful, Window,
    },
    icon,
    metrics::radius,
    px,
};

use crate::units::u150a::ModelListHost;
use crate::units::u150c::{
    ProviderEditor, ProviderEditorConfig, ProviderEditorEvent, ProviderEditorHost,
};
use crate::units::u155b::{
    CustomProviderCard, CustomProviderEvent, CustomProviderHost, CustomProviderOptions, ModelsCopy,
};
use crate::units::u155c::{
    ModelsSettingsState, ModelsSettingsStore, ModelsStatus, ProviderRow, SettingsNamespaceView,
    SettingsSchemaOperations, protocol_choices, provider_usable, reasoning_level_choices,
};

use super::logic::{
    AddMode, EditorTarget, ProviderIdentity, key_configured_of, needs_setup, provider_copy,
    remove_provider_profile, target_of,
};
use crate::units::u150c::controls::{SelectInput, Selected, control};

/// The child-slot dispatch seat of the oracle, as a narrow cross-lane facade.
/// The integrator binds `settings.models.provider-card` and
/// `settings.models.footer` contributions here; the default is an empty seat.
pub trait ModelsSlotHost {
    /// The provider-card extension for one row, or None when nothing is contributed.
    fn provider_card(
        &self,
        _provider: &crate::units::u155c::ProviderDirectoryEntry,
        _configured: bool,
        _key_configured: bool,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<AnyView> {
        None
    }
    /// The footer extension below the add block.
    fn footer(&self, _window: &mut Window, _cx: &mut App) -> Option<AnyView> {
        None
    }
}

/// The empty seat used before the shell binds contributions.
pub struct EmptySlots;

impl ModelsSlotHost for EmptySlots {}

/// Which card kind an open editor belongs to; each owns its open state so
/// closing one never discards a draft in another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Seat {
    Setup,
    Row,
    Catalog,
}

/// The Models settings section content column.
pub struct ModelsSection {
    controller: Arc<ModelsSettingsStore>,
    schema: Arc<dyn SettingsSchemaOperations>,
    write_host: Rc<dyn ProviderEditorHost>,
    list_host: Rc<dyn ModelListHost>,
    custom_host: Rc<dyn CustomProviderHost>,
    slots: Rc<dyn ModelsSlotHost>,
    snapshot: Arc<ModelsSettingsState>,
    has_ready_snapshot: bool,
    editing: Option<EditorTarget>,
    add_open: bool,
    add_mode: AddMode,
    visited: std::collections::HashSet<AddMode>,
    catalog_busy: bool,
    custom_busy: bool,
    delete_target: Option<EditorTarget>,
    deleting: bool,
    delete_failure: Option<String>,
    saved_target: Option<ProviderIdentity>,
    dismissed_setup: std::collections::HashSet<String>,
    editors: HashMap<(Seat, String), Entity<ProviderEditor>>,
    custom_card: Option<Entity<CustomProviderCard>>,
    catalog_picker: Entity<SelectInput>,
    modal_autofocused: bool,
    load_driven: bool,
    focuses: HashMap<String, FocusHandle>,
    add_button: FocusHandle,
    segmented: [FocusHandle; 2],
    modal_close: [FocusHandle; 3],
}

impl ModelsSection {
    pub fn new(
        controller: Arc<ModelsSettingsStore>,
        schema: Arc<dyn SettingsSchemaOperations>,
        write_host: Rc<dyn ProviderEditorHost>,
        list_host: Rc<dyn ModelListHost>,
        custom_host: Rc<dyn CustomProviderHost>,
        slots: Rc<dyn ModelsSlotHost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let snapshot = controller.snapshot();
        let catalog_picker = cx.new(|cx| SelectInput::new(window, cx));
        let mut this = Self {
            controller,
            schema,
            write_host,
            list_host,
            custom_host,
            slots,
            snapshot,
            has_ready_snapshot: false,
            editing: None,
            add_open: false,
            add_mode: AddMode::Catalog,
            visited: std::collections::HashSet::new(),
            catalog_busy: false,
            custom_busy: false,
            delete_target: None,
            deleting: false,
            delete_failure: None,
            saved_target: None,
            dismissed_setup: std::collections::HashSet::new(),
            editors: HashMap::new(),
            custom_card: None,
            catalog_picker,
            modal_autofocused: false,
            load_driven: false,
            focuses: HashMap::new(),
            add_button: cx.focus_handle().tab_stop(true),
            segmented: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            modal_close: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
        };
        // Picking a dormant row rebinds the catalog draft target.
        cx.subscribe(
            &this.catalog_picker,
            |view: &mut Self, _, Selected(provider), cx| {
                let picked = view
                    .snapshot
                    .rows
                    .iter()
                    .filter(|row| !row.configured)
                    .find(|row| {
                        row.entry.declaration.provider == *provider
                            && view
                                .snapshot
                                .namespaces
                                .contains_key(&row.entry.declaration.settings_ns)
                    })
                    .cloned();
                if let Some(row) = picked {
                    view.editing = Some(target_of(&row));
                    cx.notify();
                }
            },
        )
        .detach();
        this.has_ready_snapshot = this.snapshot.status == ModelsStatus::Ready;
        this.drive_load(cx);
        this
    }

    /// Forward a store publication; drafts survive background refreshes.
    pub fn update_snapshot(&mut self, snapshot: Arc<ModelsSettingsState>, cx: &mut Context<Self>) {
        if Arc::ptr_eq(&self.snapshot, &snapshot) {
            return;
        }
        self.snapshot = snapshot;
        if self.snapshot.status == ModelsStatus::Ready && !self.has_ready_snapshot {
            self.has_ready_snapshot = true;
        }
        if self.snapshot.status == ModelsStatus::Error && self.has_ready_snapshot {
            self.has_ready_snapshot = false;
        }
        // Live editors read the refreshed namespace layers; their drafts and
        // opened-at revisions stay, exactly like the oracle's useState capture.
        let namespaces = self.snapshot.namespaces.clone();
        for ((_, _), editor) in self.editors.iter_mut() {
            let ns = editor.read(cx).namespace_id().to_owned();
            if let Some(namespace) = namespaces.get(&ns) {
                editor.update(cx, |editor, cx| {
                    editor.update_namespace(namespace.clone(), cx)
                });
            }
        }
        self.drive_load(cx);
        cx.notify();
    }

    /// A new or failed surface waits for a current snapshot; background
    /// refreshes preserve its drafts.
    fn drive_load(&mut self, cx: &mut Context<Self>) {
        if self.snapshot.status != ModelsStatus::Idle || self.load_driven {
            return;
        }
        self.load_driven = true;
        let load = self.controller.load();
        cx.spawn(async move |_, _| load.refresh.await).detach();
    }

    fn focus(&mut self, cx: &mut Context<Self>, key: &str) -> FocusHandle {
        self.focuses
            .entry(key.to_owned())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    /// Reload and then announce the saved target once the directory it names is current.
    fn announce_saved(&mut self, target: ProviderIdentity, cx: &mut Context<Self>) {
        let load = self.controller.load();
        cx.spawn(async move |view, cx| {
            load.refresh.await;
            let _ = load.completion.await;
            let _ = view.update(cx, |view, cx| {
                view.saved_target = Some(target);
                cx.notify();
            });
        })
        .detach();
    }

    /// Close the add card whole, forgetting the catalog target and busy flags.
    fn close_add(&mut self, cx: &mut Context<Self>) {
        self.editing = None;
        self.add_open = false;
        self.catalog_busy = false;
        self.custom_busy = false;
        cx.notify();
    }

    fn close_editor(&mut self, changed: bool, target: ProviderIdentity, cx: &mut Context<Self>) {
        self.close_add(cx);
        if changed {
            self.announce_saved(target, cx);
        }
    }

    /// Close a setup card: dismissal is this card's own, and the provider falls
    /// back to an ordinary row for the rest of the session.
    fn close_setup(&mut self, changed: bool, target: ProviderIdentity, cx: &mut Context<Self>) {
        self.dismissed_setup.insert(target.provider.clone());
        if changed {
            self.announce_saved(target, cx);
        }
        cx.notify();
    }

    fn close_delete(&mut self, cx: &mut Context<Self>) {
        if self.deleting {
            return;
        }
        self.delete_target = None;
        self.delete_failure = None;
        cx.notify();
    }

    fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.delete_target.clone() else {
            return;
        };
        if self.deleting {
            return;
        }
        self.deleting = true;
        self.delete_failure = None;
        cx.notify();
        let host = self.write_host.clone();
        let controller = self.controller.clone();
        cx.spawn(async move |view, cx| {
            let failure = remove_provider_profile(host.as_ref(), &controller, &target).await;
            let _ = view.update(cx, |view, cx| {
                view.deleting = false;
                match failure {
                    Some(message) => view.delete_failure = Some(message),
                    None => view.delete_target = None,
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Compose the editor configuration of one target from its row, mirroring
    /// the oracle's conditional prop spreads.
    fn editor_config(
        &self,
        target: &EditorTarget,
        row: Option<&ProviderRow>,
        namespace: SettingsNamespaceView,
        hide_title: bool,
        chromeless: bool,
    ) -> ProviderEditorConfig {
        ProviderEditorConfig {
            provider: target.identity.provider.clone(),
            display_name: target.identity.display_name.clone(),
            hide_title,
            declared: target.declared,
            namespace,
            settings_path: target.settings_path.clone(),
            default_base_url: target.default_base_url.clone(),
            base_url_env: target.base_url_env.clone(),
            native_auth: target.native_auth.clone(),
            credential: row.and_then(|row| row.credential.clone()),
            credential_checks: row.and_then(|row| row.credential_checks.clone()),
            read_only: !self.snapshot.writable,
            credential_only: false,
            credential_required: false,
            auto_focus_credential: false,
            cancel_label_key: None,
            submit_label_key: None,
            submit_busy_label_key: None,
            chromeless,
        }
    }

    /// Create or reuse the editor entity of one seat, wiring the seat's own close.
    fn editor(
        &mut self,
        seat: Seat,
        target: &EditorTarget,
        row: Option<&ProviderRow>,
        namespace: SettingsNamespaceView,
        chromeless: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ProviderEditor> {
        let key = (seat, target.identity.provider.clone());
        if let Some(editor) = self.editors.get(&key) {
            return editor.clone();
        }
        let hide_title = seat == Seat::Catalog;
        let config = self.editor_config(target, row, namespace, hide_title, chromeless);
        let editor = cx.new(|cx| {
            ProviderEditor::new(
                config,
                self.schema.clone(),
                self.write_host.clone(),
                self.list_host.clone(),
                window,
                cx,
            )
        });
        let identity = target.identity.clone();
        cx.subscribe(&editor, move |view: &mut Self, _, event, cx| match event {
            ProviderEditorEvent::Close(changed) => {
                let changed = *changed;
                match seat {
                    Seat::Setup => view.close_setup(changed, identity.clone(), cx),
                    Seat::Row | Seat::Catalog => view.close_editor(changed, identity.clone(), cx),
                }
            }
            ProviderEditorEvent::Busy(busy) => {
                if seat == Seat::Catalog {
                    view.catalog_busy = *busy;
                    cx.notify();
                }
            }
            ProviderEditorEvent::SubmitCredential => {}
        })
        .detach();
        self.editors.insert(key, editor.clone());
        editor
    }

    fn namespace_of(&self, ns: &str) -> Option<SettingsNamespaceView> {
        self.snapshot.namespaces.get(ns).cloned()
    }
}

/// The mode switch, ported from `SegmentedControl`: equal-width segments over a
/// sliding raised pill. Keyboard walking follows the WAI-ARIA tabs pattern.
fn segmented_control(
    segments: [(AddMode, String, bool, Option<String>); 2],
    value: AddMode,
    disabled: bool,
    focuses: &[FocusHandle; 2],
    cx: &App,
    choose: impl Fn(AddMode, &mut Window, &mut App) + 'static,
) -> Div {
    let p = cx.theme().palette;
    let choose = Rc::new(choose);
    let mut strip = div()
        .flex()
        .gap(px(2.))
        .p(px(4.))
        .rounded(px(radius::MD))
        .bg(p.alias_interactive_bg_hover);
    let all_segments: Vec<(AddMode, String, bool, Option<String>)> = segments.into();
    for (index, (mode, label, segment_disabled, title)) in all_segments.iter().cloned().enumerate()
    {
        let active = mode == value;
        let locked = disabled || segment_disabled;
        let fire = choose.clone();
        let focus = focuses[index].clone();
        let mut tab = div()
            .id(("add-mode", index))
            .h(px(28.))
            .px(px(16.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(radius::SM))
            .text_size(px(13.))
            .line_height(px(20.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(if active {
                p.alias_label_primary
            } else {
                p.alias_label_secondary
            })
            .when(active, |tab| {
                tab.bg(p.alias_bg_layer_1)
                    .shadow(cx.theme().elevation_soft(p.alias_border_l3))
            });
        if locked {
            tab = tab.opacity(0.4);
        } else {
            tab = tab
                .cursor_pointer()
                .track_focus(&focus)
                .focus_ring(cx)
                .hover(move |s| s.text_color(p.alias_label_primary))
                .on_click(move |_, window, cx| {
                    focus.focus(window);
                    if mode != value {
                        fire(mode, window, cx);
                    }
                })
                .on_key_down({
                    let fire = choose.clone();
                    let all = all_segments.clone();
                    move |event: &KeyDownEvent, window, cx| {
                        // WAI-ARIA tabs walking: arrows step to the nearest
                        // enabled neighbour, Home/End jump to the first/last.
                        let enabled: Vec<usize> = all
                            .iter()
                            .enumerate()
                            .filter(|(_, (_, _, disabled, _))| !disabled)
                            .map(|(at, _)| at)
                            .collect();
                        let target = match event.keystroke.key.as_str() {
                            "home" => enabled.first().copied(),
                            "end" => enabled.last().copied(),
                            "left" | "up" => enabled
                                .iter()
                                .rev()
                                .copied()
                                .find(|at| *at < index)
                                .or_else(|| enabled.last().copied()),
                            "right" | "down" => enabled
                                .iter()
                                .copied()
                                .find(|at| *at > index)
                                .or_else(|| enabled.first().copied()),
                            _ => None,
                        };
                        let Some(at) = target else {
                            return;
                        };
                        cx.stop_propagation();
                        let (mode, _, _, _) = &all[at];
                        if *mode != value {
                            fire(*mode, window, cx);
                        }
                    }
                });
        }
        if let Some(title) = title {
            tab = tab.tooltip(move |_, cx| {
                cx.new(|_| crate::units::u150c::controls::Caption(title.clone()))
                    .into()
            });
        }
        strip = strip.child(tab.child(label));
    }
    strip
}

/// Compact row-action button geometry shared by Edit and Remove.
fn row_button(
    label: String,
    aria: String,
    focus: &FocusHandle,
    disabled: bool,
    danger: bool,
    cx: &App,
    action: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let node = control(aria, focus, disabled, cx, action)
        .h(px(28.))
        .px(px(10.))
        .rounded(px(radius::SM))
        .text_size(px(12.))
        .line_height(px(18.))
        .child(label);
    if danger {
        let node = node.text_color(p.alias_state_error_primary);
        if disabled {
            node
        } else {
            node.hover(move |s| s.bg(p.alias_interactive_bg_hover_danger))
        }
    } else {
        let node = node
            .border(px(0.5))
            .border_color(p.alias_border_l3)
            .text_color(p.alias_label_primary);
        if disabled {
            node
        } else {
            node.hover(move |s| s.bg(p.alias_interactive_bg_hover_solid))
        }
    }
}

// ---------------------------------------------------------------------------
// Render
// ---------------------------------------------------------------------------

/// The delete confirmation dialog, ported from the ui-primitives Modal: a
/// deferred anchored overlay with the mask, Escape/backdrop dismissal, focus
/// trapping through the tab group, and the footer actions.
fn delete_modal(
    title: String,
    close_label: String,
    description: String,
    failure: Option<&String>,
    cancel: String,
    confirm: String,
    deleting: bool,
    focuses: &[FocusHandle; 3],
    window: &Window,
    cx: &App,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let viewport = window.viewport_size();
    let p = cx.theme().palette;
    let on_close = Rc::new(on_close);
    let backdrop = on_close.clone();
    let close_x = control("modal-close-x", &focuses[2], deleting, cx, {
        let close = on_close.clone();
        move |window, cx| close(window, cx)
    })
    .w(px(28.))
    .h(px(28.))
    .rounded(px(radius::SM))
    .text_color(p.alias_label_tertiary)
    .text_size(px(16.))
    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
    .child("\u{00d7}");
    let _ = close_label;
    let mut content = div().flex().flex_col().gap(px(12.)).child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(20.))
                    .line_height(px(28.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(title),
            )
            .child(close_x),
    );
    if !description.is_empty() {
        content = content.child(
            div()
                .text_size(px(14.))
                .line_height(px(22.))
                .text_color(p.alias_label_secondary)
                .child(description),
        );
    }
    if let Some(failure) = failure {
        content = content.child(crate::units::u150c::controls::error(failure.clone(), cx));
    }
    content = content.child(
        div()
            .flex()
            .justify_end()
            .gap(px(8.))
            .mt(px(4.))
            .child(
                control("cancel-delete", &focuses[0], deleting, cx, {
                    let close = on_close.clone();
                    move |window, cx| close(window, cx)
                })
                .h(px(36.))
                .px(px(14.))
                .rounded(px(radius::MD))
                .border(px(0.5))
                .border_color(p.alias_border_l3)
                .text_size(px(14.))
                .line_height(px(22.))
                .text_color(p.alias_label_primary)
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .child(cancel),
            )
            .child(
                control("confirm-delete", &focuses[1], deleting, cx, on_confirm)
                    .h(px(36.))
                    .px(px(14.))
                    .rounded(px(radius::MD))
                    .border(px(0.5))
                    .border_color(p.alias_border_l3)
                    .text_size(px(14.))
                    .line_height(px(22.))
                    .text_color(p.alias_state_error_primary)
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover_danger))
                    .child(confirm),
            ),
    );
    let _ = close_label;
    let width = px(480.).min((viewport.width - px(32.)).max(px(0.)));
    let panel = div()
        .id("models-delete-panel")
        .w(width)
        .max_h((viewport.height - px(32.)).max(px(0.)))
        .overflow_y_scroll()
        .rounded(px(radius::PANEL))
        .p(px(24.))
        .bg(p.alias_bg_layer_2)
        .shadow(cx.theme().elevation_prominent(p.alias_border_l3))
        .text_color(p.alias_label_primary)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(content);
    let close_key = on_close.clone();
    let screen = div()
        .id("models-delete-layer")
        .w(viewport.width)
        .h(viewport.height)
        .flex()
        .items_center()
        .justify_center()
        .bg(p.alias_bg_mask_1)
        .occlude()
        .tab_group()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            if !deleting {
                backdrop(window, cx);
            }
            cx.stop_propagation();
        })
        .on_key_down(
            move |event: &KeyDownEvent, window, cx| match event.keystroke.key.as_str() {
                "escape" => {
                    if !deleting {
                        close_key(window, cx);
                    }
                    cx.stop_propagation();
                }
                "tab" => {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev();
                    } else {
                        window.focus_next();
                    }
                    cx.stop_propagation();
                }
                _ => {}
            },
        )
        .child(panel);
    div().absolute().top(px(0.)).left(px(0.)).child(
        gpui::deferred(
            gpui::anchored()
                .position(gpui::point(px(0.), px(0.)))
                .child(screen),
        )
        .with_priority(4),
    )
}

/// The compact solid credential-state dot of one row.
fn credential_dot(configured: bool, cx: &App) -> Div {
    let p = cx.theme().palette;
    div()
        .w(px(8.))
        .h(px(8.))
        .rounded(px(999.))
        .flex_none()
        .bg(if configured {
            p.alias_state_success_primary
        } else {
            p.alias_state_error_primary
        })
}

impl ModelsSection {
    /// One row or setup card of the joined directory.
    #[allow(clippy::too_many_arguments)]
    fn render_row(
        &mut self,
        row: &ProviderRow,
        any_usable: bool,
        ready: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = cx.theme().palette;
        let copy = ModelsCopy::current(cx);
        let target = target_of(row);
        let provider = row.entry.declaration.provider.clone();
        let error = row
            .entry
            .declaration
            .error
            .clone()
            .map(|text| crate::units::u150c::controls::error(text, cx).into_any_element());
        let key_configured = key_configured_of(row);
        let slot = self
            .slots
            .provider_card(&row.entry, row.configured, key_configured, window, cx);

        if needs_setup(row, any_usable) && !self.dismissed_setup.contains(&provider) {
            // First-run posture: the setup card IS the provider's presence.
            let mut card = div()
                .rounded(px(radius::LG))
                .bg(p.alias_bg_module_platform)
                .py(px(14.))
                .px(px(16.))
                .flex()
                .flex_col()
                .gap(px(14.));
            if let Some(error) = error {
                card = card.child(error);
            }
            if let Some(namespace) = self.namespace_of(&target.settings_ns) {
                let editor =
                    self.editor(Seat::Setup, &target, Some(row), namespace, true, window, cx);
                card = card.child(editor);
            }
            if let Some(slot) = slot {
                card = card.child(slot);
            }
            return card;
        }

        let open = !self.add_open
            && self
                .editing
                .as_ref()
                .is_some_and(|editing| editing.identity.provider == provider);
        let credential_configured = row.credential.as_ref().is_some_and(|c| c.configured);
        let credential_missing = !credential_configured
            && row.api_key_env.is_some()
            && row.credential.as_ref().is_some_and(|c| !c.configured);
        let is_account = provider == "deepseek-account";

        let mut identity = div().flex().items_center().gap(px(6.)).min_w(px(0.)).child(
            div()
                .text_size(px(14.))
                .line_height(px(22.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.alias_label_primary)
                .child(row.entry.declaration.display_name.clone()),
        );
        if row.entry.declaration.declared == Some(true) {
            identity = identity.child(
                div()
                    .flex_none()
                    .py(px(1.))
                    .px(px(6.))
                    .border(px(0.5))
                    .border_color(p.alias_border_l3)
                    .rounded(px(radius::XS))
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .text_color(p.alias_label_secondary)
                    .child(copy.text("customTag")),
            );
        }
        if is_account {
            identity = identity.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(p.alias_state_success_primary)
                    .child(credential_dot(true, cx))
                    .child(copy.text("accountSignedIn")),
            );
        } else if credential_configured {
            identity = identity.child(credential_dot(true, cx));
        } else if credential_missing {
            identity = identity.child(credential_dot(false, cx));
        }

        let mut actions = div().flex().items_center().gap(px(4.)).ml_auto();
        if !is_account {
            let edit_label = copy.text("edit");
            let edit_aria = provider_copy(&copy.text("editProvider"), &target.identity);
            let edit_disabled = !open && !ready;
            let focus = self.focus(cx, &format!("edit-{provider}"));
            let edit_target = target.clone();
            let weak = cx.weak_entity();
            actions = actions.child(row_button(
                edit_label,
                edit_aria,
                &focus,
                edit_disabled,
                false,
                cx,
                move |_, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if !open && view.snapshot.status != ModelsStatus::Ready {
                            return;
                        }
                        view.saved_target = None;
                        view.add_open = false;
                        if open {
                            view.editing = None;
                            view.editors
                                .remove(&(Seat::Row, edit_target.identity.provider.clone()));
                        } else {
                            view.editing = Some(edit_target.clone());
                        }
                        cx.notify();
                    });
                },
            ));
        }
        if row.removable {
            let remove_label = copy.text("remove");
            let remove_aria = provider_copy(&copy.text("removeProvider"), &target.identity);
            let remove_disabled = !self.snapshot.writable || !ready;
            let focus = self.focus(cx, &format!("remove-{provider}"));
            let remove_target = target.clone();
            let weak = cx.weak_entity();
            actions = actions.child(row_button(
                remove_label,
                remove_aria,
                &focus,
                remove_disabled,
                true,
                cx,
                move |_, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if view.snapshot.status != ModelsStatus::Ready {
                            return;
                        }
                        view.saved_target = None;
                        view.delete_failure = None;
                        view.delete_target = Some(remove_target.clone());
                        cx.notify();
                    });
                },
            ));
        }

        let mut card = div()
            .border(px(0.5))
            .border_color(p.alias_border_l4)
            .bg(p.alias_bg_layer_2)
            .rounded(px(radius::XL))
            .py(px(12.))
            .px(px(14.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(identity)
                    .child(actions),
            );
        if let Some(error) = error {
            card = card.child(error);
        }
        if let Some(slot) = slot {
            card = card.child(slot);
        }
        if open && let Some(namespace) = self.namespace_of(&target.settings_ns) {
            let editor = self.editor(Seat::Row, &target, Some(row), namespace, false, window, cx);
            card = card.child(editor);
        }
        card
    }
}
impl ModelsSection {
    /// The add card or its entry button; None when neither mode is offered.
    #[allow(clippy::too_many_arguments)]
    fn render_add_block(
        &mut self,
        ready: bool,
        addable: &[(&ProviderRow, SettingsNamespaceView)],
        draft: &Option<(EditorTarget, SettingsNamespaceView)>,
        add_row: Option<&ProviderRow>,
        pi_ai: &Option<SettingsNamespaceView>,
        protocols: &[String],
        reasoning_levels: &[String],
        mode: AddMode,
        both_offered: bool,
        catalog_offered: bool,
        custom_offered: bool,
        catalog_enabled: bool,
        custom_enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let p = cx.theme().palette;
        let copy = ModelsCopy::current(cx);
        if !self.add_open {
            if !catalog_offered && !custom_offered {
                return None;
            }
            // One entry for both ways to gain a provider; the card behind it
            // splits them. Full width, so it lines up with the rows above.
            let disabled =
                !self.snapshot.writable || !ready || (!catalog_enabled && !custom_enabled);
            let focus = self.add_button.clone();
            let weak = cx.weak_entity();
            let label = copy.text("add");
            let button = control("models-add", &focus, disabled, cx, move |_, cx| {
                let _ = weak.update(cx, |view, cx| {
                    if view.snapshot.status != ModelsStatus::Ready {
                        return;
                    }
                    let first = view
                        .snapshot
                        .rows
                        .iter()
                        .filter(|row| !row.configured)
                        .find(|row| {
                            view.snapshot
                                .namespaces
                                .contains_key(&row.entry.declaration.settings_ns)
                        })
                        .cloned();
                    let initial = if first.is_some() {
                        AddMode::Catalog
                    } else {
                        AddMode::Custom
                    };
                    view.saved_target = None;
                    view.editing = first.as_ref().map(target_of);
                    view.add_mode = initial;
                    view.visited = std::collections::HashSet::from([initial]);
                    view.add_open = true;
                    cx.notify();
                });
            })
            .flex_1()
            .min_w(px(180.))
            .gap(px(6.))
            .h(px(44.))
            .border(px(1.))
            .border_color(p.alias_border_l3)
            .rounded(px(radius::LG))
            .text_size(px(14.))
            .line_height(px(22.))
            .text_color(p.alias_label_primary)
            .hover(move |s| s.bg(p.alias_interactive_bg_hover));
            let button = button.child(icon("plus-outline").size(14.)).child(label);
            return Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(div().flex().child(button)),
            );
        }

        // ---- The open add card ----
        let switch_locked = self.catalog_busy || self.custom_busy;
        let mut modes = div().flex().flex_col().items_start().gap(px(8.));
        if both_offered {
            let weak = cx.weak_entity();
            modes = modes.child(segmented_control(
                [
                    (
                        AddMode::Catalog,
                        copy.text("addCatalog"),
                        !catalog_enabled,
                        if catalog_enabled {
                            None
                        } else {
                            Some(copy.text("addCatalogExhausted"))
                        },
                    ),
                    (
                        AddMode::Custom,
                        copy.text("addCustom"),
                        !custom_enabled,
                        if custom_enabled {
                            None
                        } else {
                            Some(copy.text("addCustomUnavailable"))
                        },
                    ),
                ],
                mode,
                switch_locked,
                &self.segmented,
                cx,
                move |next, _, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        view.add_mode = next;
                        view.visited.insert(next);
                        cx.notify();
                    });
                },
            ));
        } else {
            // One mode alone has no switch to name it, so the card carries the
            // mode as its title instead.
            modes = modes.child(
                div().flex().items_baseline().gap(px(8.)).child(
                    div()
                        .text_size(px(14.))
                        .line_height(px(22.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(copy.text(if mode == AddMode::Catalog {
                            "addCatalog"
                        } else {
                            "addCustom"
                        })),
                ),
            );
        }
        modes = modes.child(
            div()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(p.alias_label_tertiary)
                .child(copy.text(if mode == AddMode::Catalog {
                    "addCatalogHint"
                } else {
                    "addCustomHint"
                })),
        );

        let mut card = div()
            .rounded(px(radius::LG))
            .bg(p.alias_bg_module_platform)
            .py(px(14.))
            .px(px(16.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(modes);

        // The catalog panel: provider picker over the dormant row's editor.
        // Panels stay mounted (entities retained) while the card is open; only
        // the active mode renders.
        if mode == AddMode::Catalog
            && let Some((target, namespace)) = draft.clone()
        {
            let options: Vec<(String, String)> = addable
                .iter()
                .map(|(row, _)| {
                    (
                        row.entry.declaration.provider.clone(),
                        row.entry.declaration.display_name.clone(),
                    )
                })
                .collect();
            let busy = self.catalog_busy;
            let value = target.identity.provider.clone();
            self.catalog_picker
                .update(cx, |picker, cx| picker.configure(value, options, busy, cx));
            let picker_field = div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.alias_label_secondary)
                        .child(copy.text("provider")),
                )
                .child(self.catalog_picker.clone());
            let mut panel = div().flex().flex_col().gap(px(14.)).child(picker_field);
            let row = add_row.cloned();
            let editor = self.editor(
                Seat::Catalog,
                &target,
                row.as_ref(),
                namespace,
                true,
                window,
                cx,
            );
            panel = panel.child(editor);
            if let Some(row) = add_row {
                if let Some(slot) = self.slots.provider_card(
                    &row.entry,
                    row.configured,
                    key_configured_of(row),
                    window,
                    cx,
                ) {
                    panel = panel.child(slot);
                }
            }
            card = card.child(panel);
        }

        // The custom panel: the declaration form over the pi-ai namespace.
        if mode == AddMode::Custom
            && let Some(namespace) = pi_ai.clone()
        {
            if self.custom_card.is_none() {
                let taken: Vec<String> = self
                    .snapshot
                    .rows
                    .iter()
                    .map(|row| row.entry.declaration.provider.clone())
                    .collect();
                let options = CustomProviderOptions {
                    taken,
                    protocols: protocols.to_vec(),
                    reasoning_levels: reasoning_levels.to_vec(),
                    revision: namespace.revision,
                    read_only: !self.snapshot.writable,
                };
                let host = self.custom_host.clone();
                let card_entity = cx.new(|cx| CustomProviderCard::new(options, host, window, cx));
                cx.subscribe(&card_entity, |view: &mut Self, _, event, cx| match event {
                    CustomProviderEvent::Busy(busy) => {
                        view.custom_busy = *busy;
                        cx.notify();
                    }
                    CustomProviderEvent::Close(changed) => {
                        let changed = *changed;
                        view.close_add(cx);
                        if changed {
                            let load = view.controller.load();
                            cx.spawn(async move |_, _| load.refresh.await).detach();
                        }
                    }
                })
                .detach();
                self.custom_card = Some(card_entity);
            }
            if let Some(custom) = &self.custom_card {
                custom.update(cx, |custom, cx| {
                    custom.set_read_only(!self.snapshot.writable, cx)
                });
                card = card.child(div().flex().flex_col().gap(px(14.)).child(custom.clone()));
            }
        }
        Some(div().flex().flex_col().gap(px(12.)).child(card))
    }
}

impl Render for ModelsSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let copy = ModelsCopy::current(cx);
        let state = self.snapshot.clone();

        // ---- Non-ready postures ----
        if state.status == ModelsStatus::Error {
            let failure = state.error.clone().unwrap_or_default();
            let retry = copy.text("retry");
            let focus = self.focus(cx, "load-retry");
            let weak = cx.weak_entity();
            let mut section = div()
                .flex()
                .flex_col()
                .gap(px(24.))
                .max_w(px(720.))
                .w_full()
                .text_color(p.alias_label_primary)
                .child(crate::units::u150c::controls::error(
                    format!("{}: {}", copy.text("loadFailed"), failure),
                    cx,
                ));
            let retry_button = control("retry-load", &focus, false, cx, move |_, cx| {
                let _ = weak.update(cx, |view, cx| {
                    view.load_driven = false;
                    view.drive_load(cx);
                    cx.notify();
                });
            })
            .h(px(36.))
            .px(px(14.))
            .rounded(px(radius::MD))
            .border(px(0.5))
            .border_color(p.alias_border_l3)
            .text_size(px(14.))
            .line_height(px(22.))
            .text_color(p.alias_label_primary)
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .child(retry);
            section = section.child(div().flex().child(retry_button));
            return section;
        }

        let mut section = div()
            .flex()
            .flex_col()
            .gap(px(24.))
            .max_w(px(720.))
            .w_full()
            .text_color(p.alias_label_primary)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .line_height(px(24.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(copy.text("title")),
                    )
                    .child(
                        div()
                            .text_size(px(14.))
                            .line_height(px(22.))
                            .text_color(p.alias_label_tertiary)
                            .child(copy.text("intro")),
                    ),
            );
        if !self.has_ready_snapshot && state.status != ModelsStatus::Ready {
            return section;
        }

        // ---- Derived directory facts, mirroring the oracle's render math ----
        let rows: Vec<ProviderRow> = state
            .rows
            .iter()
            .map(|row| {
                if row.entry.declaration.provider == "deepseek-account" {
                    let mut row = row.clone();
                    row.entry.declaration.display_name = copy.text("deepSeekAccount");
                    row
                } else {
                    row.clone()
                }
            })
            .collect();
        let any_usable = rows.iter().any(provider_usable);
        let configured: Vec<ProviderRow> =
            rows.iter().filter(|row| row.configured).cloned().collect();
        let configurable_count = rows
            .iter()
            .filter(|row| {
                state
                    .namespaces
                    .contains_key(&row.entry.declaration.settings_ns)
            })
            .count();
        let addable: Vec<(ProviderRow, SettingsNamespaceView)> = rows
            .iter()
            .filter(|row| !row.configured)
            .filter_map(|row| {
                state
                    .namespaces
                    .get(&row.entry.declaration.settings_ns)
                    .map(|namespace| (row.clone(), namespace.clone()))
            })
            .collect();
        let pi_ai = state.namespaces.get("llm-pi-ai").cloned();
        let protocols = protocol_choices(pi_ai.as_ref(), self.schema.as_ref());
        let reasoning_levels = reasoning_level_choices(pi_ai.as_ref(), self.schema.as_ref());
        let catalog_offered = configurable_count > 0;
        let catalog_enabled = !addable.is_empty();
        let custom_offered = pi_ai.is_some();
        let custom_enabled = !protocols.is_empty();
        let both_offered = catalog_offered && custom_offered;
        let mode = if both_offered {
            self.add_mode
        } else if custom_offered {
            AddMode::Custom
        } else {
            AddMode::Catalog
        };
        let ready = state.status == ModelsStatus::Ready;

        let draft: Option<(EditorTarget, SettingsNamespaceView)> = (|| {
            if !self.add_open || !catalog_offered {
                return None;
            }
            if let Some(editing) = &self.editing
                && let Some(kept) = state.namespaces.get(&editing.settings_ns)
            {
                return Some((editing.clone(), kept.clone()));
            }
            let (row, namespace) = addable.first()?;
            Some((target_of(row), namespace.clone()))
        })();
        let add_row = draft.as_ref().and_then(|(target, _)| {
            rows.iter()
                .find(|row| row.entry.declaration.provider == target.identity.provider)
                .cloned()
        });

        let saved_identity = self.saved_target.as_ref().map(|saved| {
            rows.iter()
                .find(|row| row.entry.declaration.provider == saved.provider)
                .map(|row| ProviderIdentity {
                    provider: row.entry.declaration.provider.clone(),
                    display_name: row.entry.declaration.display_name.clone(),
                })
                .unwrap_or_else(|| saved.clone())
        });

        if !state.writable && ready {
            section = section.child(
                div()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(p.alias_state_warn_label)
                    .child(copy.text("readOnly")),
            );
        }
        if let Some(identity) = &saved_identity {
            section = section.child(
                div()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(p.alias_state_success_primary)
                    .child(provider_copy(&copy.text("savedProvider"), identity)),
            );
        }

        // ---- The provider rows ----
        let mut rows_list = div().flex().flex_col().gap(px(12.));
        for row in &configured {
            rows_list = rows_list.child(self.render_row(row, any_usable, ready, window, cx));
        }
        section = section.child(rows_list);

        // ---- The add block ----
        let addable_refs: Vec<(&ProviderRow, SettingsNamespaceView)> = addable
            .iter()
            .map(|(row, namespace)| (row, namespace.clone()))
            .collect();
        if let Some(block) = self.render_add_block(
            ready,
            &addable_refs,
            &draft,
            add_row.as_ref(),
            &pi_ai,
            &protocols,
            &reasoning_levels,
            mode,
            both_offered,
            catalog_offered,
            custom_offered,
            catalog_enabled,
            custom_enabled,
            window,
            cx,
        ) {
            section = section.child(block);
        }

        // ---- The footer slot ----
        if let Some(footer) = self.slots.footer(window, cx) {
            section = section.child(footer);
        }

        // ---- The delete confirmation modal ----
        if let Some(target) = self.delete_target.clone() {
            if !self.modal_autofocused {
                self.modal_autofocused = true;
                self.modal_close[0].focus(window);
            }
            let description = provider_copy(
                &copy.text(if target.credential_ref.is_none() {
                    "deleteDescription"
                } else {
                    "deleteDescriptionWithCredential"
                }),
                &target.identity,
            );
            let title = provider_copy(&copy.text("deleteTitle"), &target.identity);
            let confirm = provider_copy(
                &copy.text(if self.deleting {
                    "deleting"
                } else {
                    "deleteConfirm"
                }),
                &target.identity,
            );
            let failure = self.delete_failure.clone();
            let deleting = self.deleting;
            let weak_close = cx.weak_entity();
            let weak_confirm = cx.weak_entity();
            section = section.child(delete_modal(
                title,
                copy.text("close"),
                description,
                failure.as_ref(),
                copy.text("cancel"),
                confirm,
                deleting,
                &self.modal_close,
                window,
                cx,
                move |_, cx| {
                    let _ = weak_close.update(cx, |view, cx| view.close_delete(cx));
                },
                move |_, cx| {
                    let _ = weak_confirm.update(cx, |view, cx| view.confirm_delete(cx));
                },
            ));
        } else {
            self.modal_autofocused = false;
        }

        section
    }
}
