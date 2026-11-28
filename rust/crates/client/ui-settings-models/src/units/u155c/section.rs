//! GPUI Models settings section assembly mounted by the native shell.

use std::{collections::HashSet, rc::Rc, sync::Arc};

use dsh_prelude::futures::{StreamExt, channel::mpsc};
use dsh_ui_prelude::{
    ActiveTheme, FocusRing, div,
    gpui::{
        self, App, Context, Entity, EventEmitter, Focusable, FontWeight, Render,
        Subscription as GpuiSubscription, Task, Window, prelude::*, px,
    },
    icon,
    metrics::radius,
    serde_json::json,
};

use super::{
    ModelsSettingsStore, ModelsStatus, ModelsWriteHost, NativeSettingsSchemaOperations,
    ProviderRow, SettingsPathOp, SettingsSchemaOperations, derive_key_ref, protocol_choices,
    provider_usable, reasoning_level_choices,
};
use crate::units::u155b::{
    self as editors, ApiKeyField, CustomProviderCard, CustomProviderEvent, CustomProviderHost,
    CustomProviderOptions, FieldChange, ModelsCopy,
};

/// Stable provider identity used by edit and removal actions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderIdentity {
    pub provider: String,
    pub display_name: String,
    pub settings_ns: String,
    pub settings_path: Vec<String>,
    pub credential_ref: Option<String>,
}

impl ProviderIdentity {
    pub fn label(&self) -> String {
        if self.provider == self.display_name {
            self.provider.clone()
        } else {
            format!("{} ({})", self.display_name, self.provider)
        }
    }
}

fn provider_copy(template: String, target: &ProviderIdentity) -> String {
    template.replace("{provider}", &target.label())
}

fn row_target(row: &ProviderRow) -> ProviderIdentity {
    let route = &row.entry.declaration;
    let derived = derive_key_ref(&route.provider);
    let credential_ref = (row.api_key_env.as_ref() == Some(&derived)
        && row
            .credential
            .as_ref()
            .is_some_and(|credential| credential.configured && credential.writable))
    .then_some(derived);
    ProviderIdentity {
        provider: route.provider.clone(),
        display_name: route.display_name.clone(),
        settings_ns: route.settings_ns.clone(),
        settings_path: route.settings_path.clone(),
        credential_ref,
    }
}

fn key_configured(row: &ProviderRow) -> bool {
    if row.api_key_env.is_some() {
        row.credential
            .as_ref()
            .is_some_and(|credential| credential.configured)
    } else {
        row.derived_credential
            .as_ref()
            .is_some_and(|credential| credential.configured)
    }
}

fn needs_setup(row: &ProviderRow, any_usable: bool) -> bool {
    !any_usable
        && row.entry.declaration.provider != "deepseek-account"
        && row.entry.declaration.settings_path.is_empty()
        && row
            .credential
            .as_ref()
            .is_none_or(|credential| !credential.configured)
}

fn small_button(
    id: impl Into<gpui::ElementId>,
    label: String,
    disabled: bool,
    danger: bool,
    cx: &App,
    action: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let p = cx.theme().palette;
    let action = Rc::new(action);
    let click = action.clone();
    let key = action.clone();
    let mut node = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(30.))
        .px(px(11.))
        .rounded(px(radius::MD))
        .text_size(px(13.))
        .line_height(px(20.))
        .border(px(0.5))
        .border_color(if danger {
            p.alias_state_error_primary
        } else {
            p.alias_border_l3
        })
        .text_color(if danger {
            p.alias_state_error_primary
        } else {
            p.alias_label_primary
        })
        .child(label);
    if disabled {
        return node.opacity(0.4);
    }
    node = node
        .cursor_pointer()
        .focusable()
        .tab_stop(true)
        .focus_ring(cx)
        .hover(move |style| {
            style.bg(if danger {
                p.alias_interactive_bg_hover_danger
            } else {
                p.alias_interactive_bg_hover
            })
        })
        .on_click(move |_, window, cx| click(window, cx))
        .on_key_down(move |event, window, cx| {
            if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                key(window, cx);
            }
        });
    node
}

fn field_label(text: String, cx: &App) -> gpui::Div {
    div()
        .text_size(px(12.))
        .line_height(px(18.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.theme().palette.alias_label_secondary)
        .child(text)
}

fn error_text(text: String, cx: &App) -> gpui::Div {
    div()
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(cx.theme().palette.alias_state_error_primary)
        .child(text)
}

/// Inputs needed to edit the page-managed credential reference of one provider.
pub struct ProviderCredentialOptions {
    pub target: ProviderIdentity,
    pub credential_configured: bool,
    pub credential_writable: bool,
    pub credential_masked: Option<String>,
    /// Write the conventional reference into the profile before storing a new key.
    pub write_reference_in_profile: bool,
    pub read_only: bool,
}

#[derive(Clone, Copy)]
pub enum ProviderCredentialEvent {
    Close(bool),
    Busy(bool),
}

/// Credential editor shared by first-run setup, dormant-provider adoption, and row editing.
pub struct ProviderCredentialCard {
    write: Arc<dyn ModelsWriteHost>,
    options: ProviderCredentialOptions,
    key: Entity<ApiKeyField>,
    pending_removal: bool,
    committed_profile: bool,
    busy: bool,
    failure: Option<String>,
    _key_subscription: GpuiSubscription,
}

impl EventEmitter<ProviderCredentialEvent> for ProviderCredentialCard {}

impl ProviderCredentialCard {
    pub fn new(
        options: ProviderCredentialOptions,
        write: Arc<dyn ModelsWriteHost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let key = cx.new(|cx| ApiKeyField::new(window, cx));
        if options.credential_configured {
            key.update(cx, |key, cx| {
                key.set_saved_preview(
                    Some((
                        options.credential_masked.clone().unwrap_or_default(),
                        options.credential_writable,
                    )),
                    cx,
                );
            });
        }
        let subscription = cx.subscribe(&key, |view: &mut Self, _, event, cx| {
            match event {
                FieldChange::ClearSaved => view.pending_removal = true,
                FieldChange::Changed => view.pending_removal = false,
                _ => {}
            }
            view.failure = None;
            cx.notify();
        });
        let focus = key.read(cx).focus_handle(cx);
        window.focus(&focus);
        Self {
            write,
            options,
            key,
            pending_removal: false,
            committed_profile: false,
            busy: false,
            failure: None,
            _key_subscription: subscription,
        }
    }

    fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        if self.busy != busy {
            self.busy = busy;
            cx.emit(ProviderCredentialEvent::Busy(busy));
        }
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if !self.busy {
            cx.emit(ProviderCredentialEvent::Close(false));
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.options.read_only {
            return;
        }
        let draft = self.key.read(cx).value(cx).to_owned();
        let removal = self.pending_removal;
        if draft.is_empty() && !removal {
            cx.emit(ProviderCredentialEvent::Close(false));
            return;
        }
        if !removal && let Some(failure) = editors::api_key_failure(&draft) {
            self.failure = Some(ModelsCopy::current(cx).text(failure));
            cx.notify();
            return;
        }
        let write = self.write.clone();
        let reference = self
            .options
            .target
            .credential_ref
            .clone()
            .unwrap_or_else(|| derive_key_ref(&self.options.target.provider));
        let settings_ns = self.options.target.settings_ns.clone();
        let mut path = self.options.target.settings_path.clone();
        let write_reference = self.options.write_reference_in_profile && !removal;
        if write_reference {
            path.push("apiKeyEnv".into());
        }
        let committed_profile = self.committed_profile;
        self.failure = None;
        self.set_busy(true, cx);
        cx.spawn(async move |view, cx| {
            if write_reference && !committed_profile {
                let outcome = write
                    .mutate(
                        &settings_ns,
                        &[SettingsPathOp::Set {
                            path,
                            value: json!(reference),
                        }],
                        None,
                    )
                    .await;
                let refused = match outcome {
                    Ok(Ok(_)) => None,
                    Ok(Err(error)) => Some(error.message),
                    Err(error) => Some(error.to_string()),
                };
                if let Some(message) = refused {
                    let _ = view.update(cx, |view, cx| {
                        view.failure = Some(message);
                        view.set_busy(false, cx);
                    });
                    return;
                }
                let _ = view.update(cx, |view, _| {
                    view.committed_profile = true;
                });
            }
            let result = if removal {
                write.unset_credential(&reference).await
            } else {
                write.set_credential(&reference, &draft).await
            };
            let failure = match result {
                Ok(Ok(())) => None,
                Ok(Err(error)) => Some(error.message),
                Err(error) => Some(error.to_string()),
            };
            let _ = view.update(cx, |view, cx| {
                if let Some(message) = failure {
                    view.failure = Some(message);
                    view.set_busy(false, cx);
                } else {
                    cx.emit(ProviderCredentialEvent::Close(true));
                }
            });
        })
        .detach();
    }
}

impl Render for ProviderCredentialCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let copy = ModelsCopy::current(cx);
        let invalid = self.failure.is_some();
        self.key.update(cx, |key, cx| {
            key.configure(
                copy.text("keyPlaceholder"),
                self.busy || self.options.read_only,
                invalid,
                cx,
            );
        });
        let weak_cancel = cx.weak_entity();
        let weak_save = cx.weak_entity();
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .mt(px(10.))
            .p(px(12.))
            .rounded(px(radius::LG))
            .border(px(0.5))
            .border_color(p.alias_border_l3)
            .bg(p.alias_bg_module_platform)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(field_label(copy.text("keyInput"), cx))
                    .child(self.key.clone()),
            )
            .children(self.failure.clone().map(|failure| error_text(failure, cx)))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(small_button(
                        "provider-credential-cancel",
                        copy.text("cancel"),
                        self.busy,
                        false,
                        cx,
                        move |_, cx| {
                            let _ = weak_cancel.update(cx, |view, cx| view.cancel(cx));
                        },
                    ))
                    .child(small_button(
                        "provider-credential-apply",
                        copy.text(if self.busy { "applying" } else { "apply" }),
                        self.busy || self.options.read_only,
                        false,
                        cx,
                        move |_, cx| {
                            let _ = weak_save.update(cx, |view, cx| view.save(cx));
                        },
                    )),
            )
    }
}

/// Native Models settings section. It renders the exact joined provider projection
/// from `ModelsSettingsStore`; writes go through the same credentials, settings,
/// and discovery host operations as the oracle assembly.
pub struct ModelsSettingsSection {
    store: Arc<ModelsSettingsStore>,
    schema: Arc<dyn SettingsSchemaOperations>,
    write: Arc<dyn ModelsWriteHost>,
    custom_host: Rc<dyn CustomProviderHost>,
    editing: Option<String>,
    credential_card: Option<Entity<ProviderCredentialCard>>,
    add_open: bool,
    custom_card: Option<Entity<CustomProviderCard>>,
    delete_target: Option<ProviderIdentity>,
    deleting: bool,
    delete_failure: Option<String>,
    saved_provider: Option<String>,
    dismissed_setup: HashSet<String>,
    _store_subscription: super::Subscription,
    _updates: Task<()>,
    _gpui_subscriptions: Vec<GpuiSubscription>,
}

impl ModelsSettingsSection {
    pub fn new(
        store: Arc<ModelsSettingsStore>,
        schema: Arc<dyn SettingsSchemaOperations>,
        write: Arc<dyn ModelsWriteHost>,
        custom_host: Rc<dyn CustomProviderHost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (tx, mut rx) = mpsc::channel(64);
        let sender = std::sync::Mutex::new(tx);
        let subscription = store.subscribe(Arc::new(move || {
            let _ = sender.lock().unwrap().try_send(());
        }));
        let updates = cx.spawn_in(window, async move |view, cx| {
            while rx.next().await.is_some() {
                if cx
                    .update(|_, cx| {
                        let _ = view.update(cx, |_, cx| cx.notify());
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            store,
            schema,
            write,
            custom_host,
            editing: None,
            credential_card: None,
            add_open: false,
            custom_card: None,
            delete_target: None,
            deleting: false,
            delete_failure: None,
            saved_provider: None,
            dismissed_setup: HashSet::new(),
            _store_subscription: subscription,
            _updates: updates,
            _gpui_subscriptions: Vec::new(),
        }
    }

    /// Convenience constructor for the shell's platform-neutral schema binding.
    pub fn with_native_schema(
        store: Arc<ModelsSettingsStore>,
        write: Arc<dyn ModelsWriteHost>,
        custom_host: Rc<dyn CustomProviderHost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new(
            store,
            Arc::new(NativeSettingsSchemaOperations::default()),
            write,
            custom_host,
            window,
            cx,
        )
    }

    pub fn ensure_loaded(&mut self, cx: &mut Context<Self>) {
        if self.store.snapshot().status == ModelsStatus::Idle {
            self.load(cx);
        }
    }

    pub fn load(&mut self, cx: &mut Context<Self>) {
        let load = self.store.load();
        cx.spawn(async move |_, _| {
            load.refresh.await;
        })
        .detach();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if let Some(load) = self.store.refresh_if_loaded() {
            cx.spawn(async move |_, _| {
                load.refresh.await;
            })
            .detach();
        }
    }

    fn open_credential_editor(
        &mut self,
        row: ProviderRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let route = row.entry.declaration.clone();
        let target = row_target(&row);
        let write_reference =
            row.api_key_env.is_none() && row.entry.declaration.settings_ns == "llm-pi-ai";
        let credential = if row.api_key_env.is_some() {
            row.credential.clone()
        } else {
            row.derived_credential.clone()
        };
        let card = cx.new(|cx| {
            ProviderCredentialCard::new(
                ProviderCredentialOptions {
                    target,
                    credential_configured: credential
                        .as_ref()
                        .is_some_and(|credential| credential.configured),
                    credential_writable: credential
                        .as_ref()
                        .is_some_and(|credential| credential.writable),
                    credential_masked: credential
                        .as_ref()
                        .and_then(|credential| credential.masked.clone()),
                    write_reference_in_profile: write_reference,
                    read_only: !self.store.snapshot().writable,
                },
                self.write.clone(),
                window,
                cx,
            )
        });
        let saved_route = route.provider.clone();
        let subscription = cx.subscribe(&card, move |view, _, event, cx| match event {
            ProviderCredentialEvent::Close(changed) => {
                view.credential_card = None;
                view.editing = None;
                view.add_open = false;
                if *changed {
                    view.saved_provider = Some(saved_route.clone());
                    view.refresh(cx);
                }
                cx.notify();
            }
            ProviderCredentialEvent::Busy(_) => {}
        });
        self._gpui_subscriptions.push(subscription);
        self.credential_card = Some(card);
        self.editing = Some(route.provider);
    }

    fn open_row_editor(&mut self, provider: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.as_deref() == Some(provider) {
            self.editing = None;
            self.credential_card = None;
            cx.notify();
            return;
        }
        if self.store.snapshot().status != ModelsStatus::Ready {
            return;
        }
        let Some(row) = self
            .store
            .snapshot()
            .rows
            .iter()
            .find(|row| row.entry.declaration.provider == provider)
            .cloned()
        else {
            return;
        };
        self.add_open = false;
        self.custom_card = None;
        self.saved_provider = None;
        self.open_credential_editor(row, window, cx);
    }

    fn open_custom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.store.snapshot();
        let Some(namespace) = state.namespaces.get("llm-pi-ai") else {
            return;
        };
        let protocols = protocol_choices(Some(namespace), self.schema.as_ref());
        if protocols.is_empty() {
            return;
        }
        let reasoning_levels = reasoning_level_choices(Some(namespace), self.schema.as_ref());
        let options = CustomProviderOptions {
            taken: state
                .rows
                .iter()
                .map(|row| row.entry.declaration.provider.clone())
                .collect(),
            protocols,
            reasoning_levels,
            revision: namespace.revision,
            read_only: !state.writable,
        };
        let card =
            cx.new(|cx| CustomProviderCard::new(options, self.custom_host.clone(), window, cx));
        let subscription = cx.subscribe(&card, |view, _, event, cx| match event {
            CustomProviderEvent::Close(changed) => {
                view.custom_card = None;
                view.add_open = false;
                if *changed {
                    view.refresh(cx);
                }
                cx.notify();
            }
            CustomProviderEvent::Busy(_) => {}
        });
        self._gpui_subscriptions.push(subscription);
        self.custom_card = Some(card);
    }

    fn begin_delete(&mut self, target: ProviderIdentity, cx: &mut Context<Self>) {
        if self.store.snapshot().status == ModelsStatus::Ready {
            self.saved_provider = None;
            self.delete_failure = None;
            self.delete_target = Some(target);
            cx.notify();
        }
    }

    fn close_delete(&mut self, cx: &mut Context<Self>) {
        if !self.deleting {
            self.delete_target = None;
            self.delete_failure = None;
            cx.notify();
        }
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
        let write = self.write.clone();
        cx.spawn(async move |view, cx| {
            let mut failure = None;
            if let Some(reference) = target.credential_ref.clone() {
                match write.unset_credential(&reference).await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => failure = Some(error.message),
                    Err(error) => failure = Some(error.to_string()),
                }
            }
            if failure.is_none() {
                match write
                    .mutate(
                        &target.settings_ns,
                        &[SettingsPathOp::Unset {
                            path: target.settings_path.clone(),
                        }],
                        None,
                    )
                    .await
                {
                    Ok(Ok(_)) => {}
                    Ok(Err(error)) => failure = Some(error.message),
                    Err(error) => failure = Some(error.to_string()),
                }
            }
            let _ = view.update(cx, |view, cx| {
                view.deleting = false;
                if let Some(message) = failure {
                    view.delete_failure = Some(message);
                } else {
                    view.delete_target = None;
                    view.refresh(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_row(
        &mut self,
        row: &ProviderRow,
        any_usable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let p = cx.theme().palette;
        let copy = ModelsCopy::current(cx);
        let state = self.store.snapshot();
        let route = row.entry.declaration.clone();
        let target = row_target(row);
        let provider = route.provider.clone();
        let open = !self.add_open && self.editing.as_deref() == Some(provider.as_str());
        let credential_configured = row
            .credential
            .as_ref()
            .is_some_and(|credential| credential.configured);
        let credential_missing = !credential_configured
            && row.api_key_env.is_some()
            && row
                .credential
                .as_ref()
                .is_some_and(|credential| !credential.configured);
        let display_name = if route.provider == "deepseek-account" {
            copy.text("deepSeekAccount")
        } else {
            route.display_name.clone()
        };
        let setup = needs_setup(row, any_usable) && !self.dismissed_setup.contains(&route.provider);
        let mut identity = div().flex().items_center().gap(px(8.)).min_w(px(0.)).child(
            div()
                .text_size(px(14.))
                .line_height(px(22.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.alias_label_primary)
                .child(display_name),
        );
        if route.declared == Some(true) {
            identity = identity.child(
                div()
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(radius::PILL))
                    .bg(p.alias_interactive_bg_hover)
                    .text_size(px(11.))
                    .text_color(p.alias_label_secondary)
                    .child(copy.text("customTag")),
            );
        }
        if route.provider == "deepseek-account" {
            identity = identity.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_size(px(12.))
                    .text_color(p.alias_label_secondary)
                    .child(icon("check-outline").size(12.).color(p.alias_brand_primary))
                    .child(copy.text("accountSignedIn")),
            );
        } else if credential_configured || key_configured(row) {
            identity = identity.child(
                div()
                    .size(px(8.))
                    .rounded(px(radius::PILL))
                    .bg(p.alias_brand_primary),
            );
        } else if credential_missing {
            identity = identity.child(
                div()
                    .size(px(8.))
                    .rounded(px(radius::PILL))
                    .bg(p.alias_state_error_primary),
            );
        }
        let mut actions = div().flex().items_center().gap(px(8.));
        if route.provider != "deepseek-account" {
            let edit_provider = provider.clone();
            actions = actions.child(small_button(
                gpui::ElementId::Name(format!("models-edit-{provider}").into()),
                copy.text("edit"),
                !open && state.status != ModelsStatus::Ready,
                false,
                cx,
                {
                    let weak = cx.weak_entity();
                    move |window, cx| {
                        let provider = edit_provider.clone();
                        let _ =
                            weak.update(cx, |view, cx| view.open_row_editor(&provider, window, cx));
                    }
                },
            ));
        }
        if row.removable {
            let remove_target = target.clone();
            actions = actions.child(small_button(
                gpui::ElementId::Name(format!("models-remove-{provider}").into()),
                copy.text("remove"),
                !state.writable || state.status != ModelsStatus::Ready,
                true,
                cx,
                {
                    let weak = cx.weak_entity();
                    move |_, cx| {
                        let target = remove_target.clone();
                        let _ = weak.update(cx, |view, cx| view.begin_delete(target, cx));
                    }
                },
            ));
        }
        let mut card = div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(8.))
            .py(px(12.))
            .border_b(px(0.5))
            .border_color(p.alias_border_l2)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(identity)
                    .child(actions),
            );
        if let Some(error) = &route.error {
            card = card.child(error_text(error.clone(), cx));
        }
        if setup {
            card = card.child(
                div()
                    .text_size(px(12.))
                    .text_color(p.alias_label_secondary)
                    .child(copy.text("addCatalogHint")),
            );
        }
        if open && let Some(editor) = &self.credential_card {
            card = card.child(editor.clone());
        }
        let _ = window;
        card
    }
}

impl Render for ModelsSettingsSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_loaded(cx);
        let state = self.store.snapshot();
        let p = cx.theme().palette;
        let copy = ModelsCopy::current(cx);
        let mut section = div().flex().flex_col().w_full().gap(px(12.)).child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(px(15.))
                        .line_height(px(22.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.alias_label_primary)
                        .child(copy.text("title")),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .text_color(p.alias_label_secondary)
                        .child(copy.text("intro")),
                ),
        );
        if state.status == ModelsStatus::Error {
            let weak = cx.weak_entity();
            return section
                .child(error_text(
                    format!(
                        "{}: {}",
                        copy.text("loadFailed"),
                        state.error.clone().unwrap_or_default()
                    ),
                    cx,
                ))
                .child(small_button(
                    "models-retry",
                    copy.text("retry"),
                    false,
                    false,
                    cx,
                    move |_, cx| {
                        let _ = weak.update(cx, |view, cx| view.load(cx));
                    },
                ));
        }
        if state.status != ModelsStatus::Ready && state.rows.is_empty() {
            return section.child(
                div()
                    .text_size(px(13.))
                    .text_color(p.alias_label_secondary)
                    .child(copy.text("title")),
            );
        }
        if !state.writable {
            section = section.child(
                div()
                    .text_size(px(12.))
                    .text_color(p.alias_label_secondary)
                    .child(copy.text("readOnly")),
            );
        }
        if let Some(saved) = &self.saved_provider {
            let target = state
                .rows
                .iter()
                .find(|row| row.entry.declaration.provider == *saved)
                .map(row_target)
                .unwrap_or_else(|| ProviderIdentity {
                    provider: saved.clone(),
                    display_name: saved.clone(),
                    settings_ns: String::new(),
                    settings_path: Vec::new(),
                    credential_ref: None,
                });
            section = section.child(
                div()
                    .text_size(px(12.))
                    .text_color(p.alias_brand_primary)
                    .child(provider_copy(copy.text("savedProvider"), &target)),
            );
        }
        let any_usable = state.rows.iter().any(provider_usable);
        let configured: Vec<_> = state
            .rows
            .iter()
            .filter(|row| row.configured)
            .cloned()
            .collect();
        let mut rows = div().flex().flex_col().w_full();
        for row in &configured {
            rows = rows.child(self.render_row(row, any_usable, window, cx));
        }
        section = section.child(rows);

        let addable: Vec<_> = state
            .rows
            .iter()
            .filter(|row| {
                !row.configured
                    && state
                        .namespaces
                        .contains_key(&row.entry.declaration.settings_ns)
            })
            .cloned()
            .collect();
        let pi_ai = state.namespaces.get("llm-pi-ai");
        let custom_available = pi_ai.is_some_and(|namespace| {
            !protocol_choices(Some(namespace), self.schema.as_ref()).is_empty()
        });
        if self.add_open {
            let mut add = div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .p(px(12.))
                .rounded(px(radius::LG))
                .border(px(0.5))
                .border_color(p.alias_border_l3)
                .bg(p.alias_bg_module_platform);
            if !addable.is_empty() {
                add = add.child(field_label(copy.text("addCatalog"), cx)).child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.alias_label_secondary)
                        .child(copy.text("addCatalogHint")),
                );
                for row in addable.clone() {
                    let provider = row.entry.declaration.provider.clone();
                    let name = row.entry.declaration.display_name.clone();
                    let weak = cx.weak_entity();
                    add = add.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(name)
                            .child(small_button(
                                gpui::ElementId::Name(format!("models-adopt-{provider}").into()),
                                copy.text("edit"),
                                !state.writable,
                                false,
                                cx,
                                move |window, cx| {
                                    let row = row.clone();
                                    let _ = weak.update(cx, |view, cx| {
                                        view.open_credential_editor(row, window, cx)
                                    });
                                },
                            )),
                    );
                }
            }
            if custom_available {
                if let Some(card) = &self.custom_card {
                    add = add.child(card.clone());
                } else {
                    let weak = cx.weak_entity();
                    add = add.child(small_button(
                        "models-add-custom",
                        copy.text("addCustom"),
                        !state.writable,
                        false,
                        cx,
                        move |window, cx| {
                            let _ = weak.update(cx, |view, cx| view.open_custom(window, cx));
                        },
                    ));
                }
                add = add.child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.alias_label_secondary)
                        .child(copy.text("addCustomHint")),
                );
            }
            let weak = cx.weak_entity();
            add = add.child(div().flex().justify_end().child(small_button(
                "models-add-cancel",
                copy.text("cancel"),
                false,
                false,
                cx,
                move |_, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        view.add_open = false;
                        view.custom_card = None;
                        view.credential_card = None;
                        view.editing = None;
                        cx.notify();
                    });
                },
            )));
            section = section.child(add);
        } else if !addable.is_empty() || custom_available {
            let weak = cx.weak_entity();
            section = section.child(div().w_full().child(small_button(
                "models-add",
                format!("+ {}", copy.text("add")),
                !state.writable || state.status != ModelsStatus::Ready,
                false,
                cx,
                move |_, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if view.store.snapshot().status == ModelsStatus::Ready {
                            view.add_open = true;
                            view.editing = None;
                            view.credential_card = None;
                            view.saved_provider = None;
                            cx.notify();
                        }
                    });
                },
            )));
        }

        if let Some(target) = self.delete_target.clone() {
            let title = provider_copy(copy.text("deleteTitle"), &target);
            let description = provider_copy(
                copy.text(if target.credential_ref.is_some() {
                    "deleteDescriptionWithCredential"
                } else {
                    "deleteDescription"
                }),
                &target,
            );
            let cancel_weak = cx.weak_entity();
            let confirm_weak = cx.weak_entity();
            let confirm_text = provider_copy(
                copy.text(if self.deleting {
                    "deleting"
                } else {
                    "deleteConfirm"
                }),
                &target,
            );
            let mut dialog = div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .mt(px(8.))
                .p(px(14.))
                .rounded(px(radius::LG))
                .border(px(0.5))
                .border_color(p.alias_state_error_primary)
                .bg(p.alias_bg_module_platform)
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.alias_label_primary)
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .text_color(p.alias_label_secondary)
                        .child(description),
                );
            if let Some(failure) = &self.delete_failure {
                dialog = dialog.child(error_text(failure.clone(), cx));
            }
            dialog = dialog.child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(small_button(
                        "models-delete-cancel",
                        copy.text("cancel"),
                        self.deleting,
                        false,
                        cx,
                        move |_, cx| {
                            let _ = cancel_weak.update(cx, |view, cx| view.close_delete(cx));
                        },
                    ))
                    .child(small_button(
                        "models-delete-confirm",
                        confirm_text,
                        self.deleting,
                        true,
                        cx,
                        move |_, cx| {
                            let _ = confirm_weak.update(cx, |view, cx| view.confirm_delete(cx));
                        },
                    )),
            );
            section = section.child(dialog);
        }
        section
    }
}
