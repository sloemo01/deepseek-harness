//! GPUI composition of the migrated plugin-manager store and exact native page.
//!
//! This entity is intentionally thin: user gestures enter `PluginManagerModel`,
//! the reducer emits transport-neutral effects, and this adapter performs those
//! effects against the Host remote namespace using object-shaped Typert args.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dsh_client_ui_plugin_manager::units::{
    u151a::{Dispatch, PageGesture, PageInput, SlotContent, render_plugin_manager_page},
    u153a::config_ledger::ConfigLedger,
    u153b::{
        effects::{Action, Analytics, Effect, Event},
        manager::Manager,
        model::PluginManagerModel,
        navigation::View,
        protocol::{RequestId, TransportError},
        state::RegistryChoice,
        wire,
    },
    u153c::{slots::Tab, versions::Disclosure},
};
use dsh_ui_prelude::{
    Locale,
    composer::ComposerInput,
    gpui::{Context, Entity, Render, Subscription, Timer, Window, prelude::*},
};
use serde_json::{Value, json};

use crate::{HostBridge, HostRpcError};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn transport(error: HostRpcError) -> TransportError {
    TransportError {
        code: error.code,
        message: error.message,
    }
}

fn registry_file() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".config"))
        })
        .or_else(|| std::env::var_os("APPDATA").map(std::path::PathBuf::from))?;
    Some(base.join("dsh").join("plugin-manager.json"))
}

fn read_registry_choice() -> Option<RegistryChoice> {
    let value = std::fs::read_to_string(registry_file()?).ok()?;
    let value = serde_json::from_str::<Value>(&value).ok()?;
    match value.get("kind").and_then(Value::as_str) {
        Some("offered") => Some(RegistryChoice::Offered(
            value
                .get("registry")
                .and_then(|registry| {
                    if registry.is_null() {
                        Some(None)
                    } else {
                        registry.as_str().map(|text| Some(text.to_owned()))
                    }
                })
                .unwrap_or(None),
        )),
        Some("custom") => value
            .get("url")
            .and_then(Value::as_str)
            .map(|url| RegistryChoice::Custom(url.to_owned())),
        _ => None,
    }
}

fn write_registry_choice(choice: &RegistryChoice) {
    let Some(path) = registry_file() else { return };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let value = match choice {
        RegistryChoice::Offered(registry) => json!({ "kind": "offered", "registry": registry }),
        RegistryChoice::Custom(url) => json!({ "kind": "custom", "url": url }),
    };
    let _ = std::fs::write(path, value.to_string());
}

pub struct PluginManagerSurface {
    host_bridge: HostBridge,
    model: PluginManagerModel,
    ledger: ConfigLedger,
    tabs: Vec<Tab>,
    locale: Locale,
    dispatch: Dispatch,
    install_spec_editor: Option<Entity<ComposerInput>>,
    install_spec_subscription: Option<Subscription>,
    install_registry_editor: Option<Entity<ComposerInput>>,
    install_registry_subscription: Option<Subscription>,
    row_filter_editors: HashMap<String, Entity<ComposerInput>>,
    row_filter_subscriptions: HashMap<String, Subscription>,
    row_filters: HashMap<String, String>,
    version_disclosures: HashMap<String, Disclosure>,
    install_guide_open: bool,
    activated: Option<String>,
    viewport_width: f32,
}

impl PluginManagerSurface {
    pub fn new(
        host_bridge: HostBridge,
        locale: Locale,
        viewport_width: f32,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        static REQUESTS: AtomicU64 = AtomicU64::new(1);
        let manager = Manager::new(
            read_registry_choice(),
            move || {
                let sequence = REQUESTS.fetch_add(1, AtomicOrdering::Relaxed);
                RequestId(format!("gpui-{sequence}-{}", uuid::Uuid::new_v4()))
            },
            |left, right| left.cmp(right),
        );
        let model = PluginManagerModel::new(manager);
        let entity = cx.entity();
        let dispatch: Dispatch = Rc::new(move |gesture, _window, cx| {
            let _ = entity.update(cx, |surface, cx| surface.gesture(gesture, cx));
        });
        let mut this = Self {
            host_bridge,
            model,
            ledger: ConfigLedger::default(),
            tabs: Vec::new(),
            locale,
            dispatch,
            install_spec_editor: None,
            install_spec_subscription: None,
            install_registry_editor: None,
            install_registry_subscription: None,
            row_filter_editors: HashMap::new(),
            row_filter_subscriptions: HashMap::new(),
            row_filters: HashMap::new(),
            version_disclosures: HashMap::new(),
            install_guide_open: false,
            activated: None,
            viewport_width,
        };
        let effects = this.model.act(Action::Load, now_ms(), cx);
        this.run_effects(effects, cx);
        this
    }

    pub fn host_event(&mut self, name: &str, args: &Value, cx: &mut Context<Self>) {
        let first = args.as_array().and_then(|values| values.first()).cloned();
        let event = match (name, first) {
            ("plugin-manager/install-state", Some(value)) => {
                wire::install_progress(value).ok().map(Event::Progress)
            }
            ("plugin-manager/install-log", Some(value)) => {
                wire::install_log(value).ok().map(Event::Log)
            }
            ("plugin-manager/update-state", Some(value)) => wire::update_progress(value)
                .ok()
                .map(|(request, step)| Event::UpdateProgress(request, step)),
            ("plugin-manager/changed", _) => {
                let effects = self.model.host_changed(cx);
                self.run_effects(effects, cx);
                return;
            }
            _ => None,
        };
        if let Some(event) = event {
            self.receive(event, cx);
        }
    }

    fn gesture(&mut self, gesture: PageGesture, cx: &mut Context<Self>) {
        match gesture {
            PageGesture::Manager(action) => self.act(action, cx),
            PageGesture::Navigate(view) => {
                self.model.set_view(view, cx);
                self.ensure_inputs(cx);
            }
            PageGesture::Tab(tab) => self.model.set_tab(tab, cx),
            PageGesture::Activate(name) => {
                self.activated = name;
                cx.notify();
            }
            PageGesture::VersionDisclosure {
                package,
                prereleases,
            } => {
                let disclosure = self
                    .version_disclosures
                    .entry(package)
                    .or_insert(Disclosure {
                        open: false,
                        prereleases: false,
                    });
                if prereleases {
                    disclosure.prereleases = !disclosure.prereleases;
                } else {
                    disclosure.toggle();
                }
                cx.notify();
            }
            PageGesture::InstallGuideToggle => {
                self.install_guide_open = !self.install_guide_open;
                cx.notify();
            }
        }
    }

    fn act(&mut self, action: Action, cx: &mut Context<Self>) {
        let effects = self.model.act(action, now_ms(), cx);
        self.run_effects(effects, cx);
        self.ensure_inputs(cx);
    }

    fn receive(&mut self, event: Event, cx: &mut Context<Self>) {
        let effects = self.model.receive(event, now_ms(), cx);
        self.run_effects(effects, cx);
        self.ensure_inputs(cx);
    }

    fn run_effects(&mut self, effects: Vec<Effect>, cx: &mut Context<Self>) {
        for effect in effects {
            self.run_effect(effect, cx);
        }
    }

    fn answer<T>(
        result: Result<Value, HostRpcError>,
        decode: impl FnOnce(Value) -> Result<T, TransportError>,
    ) -> Result<T, TransportError> {
        match result {
            Ok(value) => decode(value),
            Err(error) => Err(transport(error)),
        }
    }

    fn settle<T>(
        cx: &mut Context<Self>,
        call: futures::future::LocalBoxFuture<'static, Result<Value, HostRpcError>>,
        decode: impl FnOnce(Value) -> Result<T, TransportError> + 'static,
        event: impl FnOnce(Result<T, TransportError>) -> Event + 'static,
    ) where
        T: 'static,
    {
        cx.spawn(async move |this, cx| {
            let answer = Self::answer(call.await, decode);
            let event = event(answer);
            let _ = this.update(cx, |surface, cx| surface.receive(event, cx));
        })
        .detach();
    }

    fn run_effect(&mut self, effect: Effect, cx: &mut Context<Self>) {
        match effect {
            Effect::ReadInventory(ticket) => {
                let call = self
                    .host_bridge
                    .rpc_local_object("pluginInventory/list", json!({}));
                Self::settle(cx, call, wire::management_available, move |answer| {
                    Event::Inventory(ticket, answer)
                });
            }
            Effect::ReadPackages(ticket) => {
                let bundles = self
                    .host_bridge
                    .rpc_local_object("pluginManager/listBundles", json!({}));
                let plugins = self
                    .host_bridge
                    .rpc_local_object("pluginManager/listPlugins", json!({}));
                cx.spawn(async move |this, cx| {
                    let (bundles, plugins) = futures::future::join(bundles, plugins).await;
                    let answer = match (bundles, plugins) {
                        (Ok(bundles), Ok(plugins)) => {
                            match (wire::bundles(bundles), wire::plugins(plugins)) {
                                (Ok(bundles), Ok(plugins)) => Ok((bundles, plugins)),
                                (Err(error), _) | (_, Err(error)) => Err(error),
                            }
                        }
                        (Err(error), _) | (_, Err(error)) => Err(transport(error)),
                    };
                    let _ = this.update(cx, |surface, cx| {
                        surface.receive(Event::Packages(ticket, answer), cx)
                    });
                })
                .detach();
            }
            Effect::WaitRefresh { ticket, delay_ms } => {
                cx.spawn(async move |this, cx| {
                    Timer::after(Duration::from_millis(delay_ms)).await;
                    let _ = this.update(cx, |surface, cx| {
                        surface.receive(Event::RefreshTimer(ticket), cx)
                    });
                })
                .detach();
            }
            Effect::ReadRegistries(ticket) => {
                let call = self
                    .host_bridge
                    .rpc_local_object("pluginManager/registries", json!({}));
                Self::settle(cx, call, wire::registries, move |answer| {
                    Event::Registries(ticket, answer)
                });
            }
            Effect::ProbeFastest(ticket) => {
                let call = self
                    .host_bridge
                    .rpc_local_object("pluginRegistryProbe/fastest", json!({}));
                Self::settle(cx, call, wire::fastest, move |answer| {
                    Event::Fastest(ticket, answer)
                });
            }
            Effect::Inspect {
                ticket,
                spec,
                registry,
            } => {
                let call = self.host_bridge.rpc_local_object(
                    "pluginManager/inspect",
                    json!({ "spec": spec, "options": { "registry": registry } }),
                );
                Self::settle(cx, call, wire::inspection, move |answer| {
                    Event::Inspected(ticket, answer)
                });
            }
            Effect::AbortInspect(_) => {
                // Unary HTTP inspection cannot be aborted by this transport; the
                // reducer's ticket check discards the late reply, exactly as an
                // aborted oracle promise never settles into the store.
            }
            Effect::Install {
                request,
                spec,
                enabled,
                registry,
                save_exact,
                approved_builds,
            } => {
                let mut options = json!({
                    "enabled": enabled,
                    "requestId": request.0.clone(),
                    "registry": registry,
                });
                if let Some(save_exact) = save_exact {
                    options["saveExact"] = json!(save_exact);
                }
                if let Some(approved_builds) = approved_builds {
                    options["approvedBuilds"] = json!(approved_builds);
                }
                let call = self.host_bridge.rpc_local_object(
                    "pluginManager/installBundle",
                    json!({ "spec": spec, "options": options }),
                );
                Self::settle(cx, call, wire::change, move |answer| {
                    Event::Installed(request, answer)
                });
            }
            Effect::WaitForInstall(request) => {
                let call = self.host_bridge.rpc_local_object(
                    "pluginManager/waitForInstall",
                    json!({ "requestId": request.0.clone() }),
                );
                Self::settle(cx, call, wire::optional_change, move |answer| {
                    Event::Reconciled(request, answer)
                });
            }
            Effect::CancelInstall(request, ticket) => {
                let call = self.host_bridge.rpc_local_object(
                    "pluginManager/cancelInstall",
                    json!({ "requestId": request.0.clone() }),
                );
                Self::settle(cx, call, wire::cancellation, move |answer| {
                    Event::Cancelled(request, ticket, answer)
                });
            }
            Effect::SetEnabled {
                ticket,
                package,
                enabled,
            } => {
                let call = self.host_bridge.rpc_local_object(
                    "pluginManager/setBundleEnabled",
                    json!({ "name": package, "enabled": enabled }),
                );
                Self::settle(cx, call, wire::change, move |answer| {
                    Event::Changed(ticket, answer)
                });
            }
            Effect::SetRowEnabled {
                ticket,
                entry,
                enabled,
            } => {
                let call = self.host_bridge.rpc_local_object(
                    "pluginManager/setPluginEnabled",
                    json!({ "entryId": entry.0, "enabled": enabled }),
                );
                Self::settle(cx, call, wire::change, move |answer| {
                    Event::Changed(ticket, answer)
                });
            }
            Effect::Remove { ticket, package } => {
                let call = self
                    .host_bridge
                    .rpc_local_object("pluginManager/removeBundle", json!({ "name": package }));
                Self::settle(cx, call, wire::change, move |answer| {
                    Event::Changed(ticket, answer)
                });
            }
            Effect::ListVersions { ticket, package } => {
                let call = self.host_bridge.rpc_local_object(
                    "pluginManager/listVersions",
                    json!({ "name": package, "options": {} }),
                );
                Self::settle(cx, call, wire::versions, move |answer| {
                    Event::Versions(ticket, answer)
                });
            }
            Effect::Update {
                request,
                package,
                version,
                source,
            } => {
                let options = match source {
                    dsh_client_ui_plugin_manager::units::u153b::state::UpdateSource::Registry(
                        registry,
                    ) => {
                        json!({ "registry": registry, "requestId": request.0.clone() })
                    }
                    dsh_client_ui_plugin_manager::units::u153b::state::UpdateSource::Git {
                        spec,
                    } => {
                        json!({ "spec": spec, "requestId": request.0.clone() })
                    }
                };
                let call = self.host_bridge.rpc_local_object(
                    "pluginManager/updateBundle",
                    json!({ "name": package, "version": version, "options": options }),
                );
                Self::settle(cx, call, wire::update_result, move |answer| {
                    Event::Updated(request, answer)
                });
            }
            Effect::RememberRegistry(choice) => write_registry_choice(&choice),
            Effect::Analytics(event) => self.analytics(event),
            Effect::InvalidateDetails => {
                // Detail documents are read through the sibling controller when a
                // document slot is mounted; the reducer still owns this hook.
            }
            Effect::DisposeDetails => {
                self.install_spec_editor = None;
                self.install_spec_subscription = None;
                self.install_registry_editor = None;
                self.install_registry_subscription = None;
            }
        }
    }

    fn analytics(&self, event: Analytics) {
        let _ = event;
    }

    fn input(&mut self, initial: &str, cx: &mut Context<Self>) -> Entity<ComposerInput> {
        cx.new(|cx| ComposerInput::new(dsh_ui_prelude::composer::Draft::new(initial), "", cx))
    }

    fn ensure_inputs(&mut self, cx: &mut Context<Self>) {
        let install = self.model.snapshot().install.clone();
        if install.open {
            if self.install_spec_editor.is_none() {
                let editor = self.input(&install.spec, cx);
                let subscription = cx.subscribe(&editor, |this, editor, event, cx| {
                    if matches!(
                        event,
                        dsh_ui_prelude::composer::ComposerInputEvent::DraftChanged
                    ) {
                        let text = editor.read(cx).draft().text().to_owned();
                        this.act(Action::EditInstall(text), cx);
                    }
                });
                self.install_spec_subscription = Some(subscription);
                self.install_spec_editor = Some(editor);
            }
            if install.registry_open && self.install_registry_editor.is_none() {
                let initial = match &install.registry {
                    RegistryChoice::Custom(url) => url.clone(),
                    RegistryChoice::Offered(_) => String::new(),
                };
                let editor = self.input(&initial, cx);
                let subscription = cx.subscribe(&editor, |this, editor, event, cx| {
                    if matches!(
                        event,
                        dsh_ui_prelude::composer::ComposerInputEvent::DraftChanged
                    ) {
                        let text = editor.read(cx).draft().text().to_owned();
                        this.act(Action::ChooseRegistry(RegistryChoice::Custom(text)), cx);
                    }
                });
                self.install_registry_subscription = Some(subscription);
                self.install_registry_editor = Some(editor);
            }
            if !install.registry_open {
                self.install_registry_editor = None;
                self.install_registry_subscription = None;
            }
            if let Some(editor) = self.install_spec_editor.clone() {
                let current = editor.read(cx).draft().text().to_owned();
                if current != install.spec {
                    editor.update(cx, |editor, cx| {
                        editor.set_draft(dsh_ui_prelude::composer::Draft::new(&install.spec), cx)
                    });
                }
            }
            if let Some(editor) = self.install_registry_editor.clone() {
                let wanted = match &install.registry {
                    RegistryChoice::Custom(url) => url.clone(),
                    RegistryChoice::Offered(_) => String::new(),
                };
                if editor.read(cx).draft().text() != wanted {
                    editor.update(cx, |editor, cx| {
                        editor.set_draft(dsh_ui_prelude::composer::Draft::new(&wanted), cx)
                    });
                }
            }
        } else {
            self.install_spec_editor = None;
            self.install_spec_subscription = None;
            self.install_registry_editor = None;
            self.install_registry_subscription = None;
        }

        let mut needed = Vec::new();
        for package in &self.model.snapshot().packages {
            if package.rows.len() > 10 && !self.row_filter_editors.contains_key(&package.name) {
                needed.push(package.name.clone());
            }
        }
        for package in needed {
            let editor = self.input("", cx);
            let key = package.clone();
            let subscription = cx.subscribe(&editor, move |this, editor, event, cx| {
                if matches!(
                    event,
                    dsh_ui_prelude::composer::ComposerInputEvent::DraftChanged
                ) {
                    let text = editor.read(cx).draft().text().to_owned();
                    if text.len() <= 4096 {
                        this.row_filters.insert(key.clone(), text);
                        cx.notify();
                    }
                }
            });
            self.row_filter_subscriptions
                .insert(package.clone(), subscription);
            self.row_filter_editors.insert(package, editor);
        }
        let names: std::collections::HashSet<&str> = self
            .model
            .snapshot()
            .packages
            .iter()
            .map(|package| package.name.as_str())
            .collect();
        self.row_filter_editors
            .retain(|package, _| names.contains(package.as_str()));
        self.row_filter_subscriptions
            .retain(|package, _| names.contains(package.as_str()));
        let editor_keys: std::collections::HashSet<String> =
            self.row_filter_editors.keys().cloned().collect();
        self.row_filters
            .retain(|package, _| editor_keys.contains(package));
    }
}

impl Render for PluginManagerSurface {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.viewport_width = f32::from(_window.viewport_size().width);
        self.ensure_inputs(cx);
        let input = PageInput {
            snapshot: self.model.snapshot(),
            navigation: self.model.navigation(),
            ledger: &self.ledger,
            tabs: &self.tabs,
            locale: self.locale,
            viewport_width: self.viewport_width,
            slots: SlotContent::default(),
            row_filters: &self.row_filters,
            version_disclosures: &self.version_disclosures,
            install_guide_open: self.install_guide_open,
            install_spec_editor: self.install_spec_editor.clone(),
            install_registry_editor: self.install_registry_editor.clone(),
            row_filter_editors: &self.row_filter_editors,
            activated: self.activated.as_deref(),
        };
        dsh_ui_prelude::div()
            .size_full()
            .child(render_plugin_manager_page(input, self.dispatch.clone(), cx))
    }
}
