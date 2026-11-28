//! GPUI plugin lifecycle surface backed by the Host plugin-manager remote namespace.

use std::collections::{BTreeMap, HashMap};
use std::sync::mpsc;

use dsh_client_ui_plugin_manager::units::u159a::{NoCommon, PluginManagerCopy};
use dsh_ui_prelude::ActiveTheme;
use dsh_ui_prelude::composer::{ComposerInput, Draft};
use dsh_ui_prelude::gpui::{
    App, Context, Entity, FontWeight, Render, SharedString, Window, div, prelude::*, px,
};
use serde_json::{Value, json};

use crate::{HostBridge, HostEvent};

fn tr(cx: &App, key: &str) -> String {
    PluginManagerCopy::from_app(cx).t_key(key, None, &NoCommon)
}

fn tr_with(cx: &App, key: &str, params: &[(&str, &str)]) -> String {
    PluginManagerCopy::from_app(cx).t_key(key, Some(params), &NoCommon)
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn localized(value: Option<&Value>) -> Option<String> {
    let value = value?;
    if let Some(text) = value.as_str() {
        return Some(text.to_owned());
    }
    value
        .get("en")
        .and_then(Value::as_str)
        .or_else(|| value.as_object()?.values().find_map(Value::as_str))
        .map(str::to_owned)
}

fn error_text(value: &Value) -> Option<String> {
    let error = value.get("error")?;
    error
        .get("diagnostic")
        .and_then(Value::as_str)
        .or_else(|| error.get("message").and_then(Value::as_str))
        .or_else(|| error.get("code").and_then(Value::as_str))
        .map(str::to_owned)
}

fn result_error(value: &Value) -> Option<String> {
    if value.get("ok").and_then(Value::as_bool) == Some(false) {
        return value
            .get("error")
            .and_then(error_text)
            .or_else(|| {
                value
                    .get("error")
                    .and_then(|e| text(e, "code"))
                    .map(str::to_owned)
            })
            .or_else(|| Some("operation-error".to_owned()));
    }
    value.get("error").and_then(error_text)
}

/// Native plugin lifecycle controller. It keeps the wire payloads typed as JSON at
/// the transport edge and performs the same remote operations as the oracle page.
pub struct PluginManagerSurface {
    bridge: HostBridge,
    events: mpsc::Sender<HostEvent>,
    bundles: Vec<Value>,
    entries: Vec<Value>,
    loading: bool,
    error: Option<String>,
    notice: Option<String>,
    selected: Option<String>,
    install_open: bool,
    install_editor: Entity<ComposerInput>,
    install_request: Option<String>,
    install_lines: Vec<String>,
    pending_builds: Vec<String>,
    pending_spec: Option<String>,
    confirm_remove: Option<String>,
    versions: HashMap<String, Value>,
    pending_versions: Option<String>,
    busy: BTreeMap<String, bool>,
}

impl PluginManagerSurface {
    pub fn new(
        bridge: HostBridge,
        events: mpsc::Sender<HostEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let _ = window;
        let install_editor =
            cx.new(|cx| ComposerInput::new(Draft::new(""), "plugin-manager-install-spec", cx));
        let mut this = Self {
            bridge,
            events,
            bundles: Vec::new(),
            entries: Vec::new(),
            loading: false,
            error: None,
            notice: None,
            selected: None,
            install_open: false,
            install_editor,
            install_request: None,
            install_lines: Vec::new(),
            pending_builds: Vec::new(),
            pending_spec: None,
            confirm_remove: None,
            versions: HashMap::new(),
            pending_versions: None,
            busy: BTreeMap::new(),
        };
        this.refresh(cx);
        this
    }

    fn call(&self, method: &'static str, args: Value) {
        self.bridge
            .spawn_rpc_object(method, args, self.events.clone());
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        self.error = None;
        self.call("pluginInventory/list", json!({}));
        self.call("pluginManager/listBundles", json!({}));
        self.call("pluginManager/listPlugins", json!({}));
        cx.notify();
    }

    pub fn handle_rpc(
        &mut self,
        method: &str,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        match method {
            "pluginManager/listBundles" => match result {
                Ok(value) => {
                    self.bundles = value.as_array().cloned().unwrap_or_default();
                    self.loading = false;
                    self.error = None;
                }
                Err(error) => {
                    self.loading = false;
                    self.error = Some(error);
                }
            },
            "pluginManager/listPlugins" => {
                if let Ok(value) = result {
                    self.entries = value.as_array().cloned().unwrap_or_default();
                }
            }
            "pluginInventory/list" => {
                if let Err(error) = result {
                    self.notice = Some(error);
                }
            }
            "pluginManager/setBundleEnabled" | "pluginManager/setPluginEnabled" => {
                if let Ok(value) = result {
                    if let Some(error) = result_error(&value) {
                        self.notice = Some(error);
                    }
                } else if let Err(error) = result {
                    self.notice = Some(error);
                }
                self.busy.clear();
                self.refresh(cx);
                return;
            }
            "pluginManager/removeBundle" => {
                match result {
                    Ok(value) => {
                        if let Some(error) = result_error(&value) {
                            self.notice = Some(error);
                        }
                    }
                    Err(error) => self.notice = Some(error),
                }
                self.confirm_remove = None;
                self.refresh(cx);
                return;
            }
            "pluginManager/installBundle" => match result {
                Ok(value) => {
                    self.pending_builds = value
                        .get("pendingBuilds")
                        .and_then(Value::as_array)
                        .map(|builds| {
                            builds
                                .iter()
                                .filter_map(Value::as_str)
                                .map(str::to_owned)
                                .collect()
                        })
                        .unwrap_or_default();
                    match text(&value, "application") {
                        Some("failed") => {
                            self.install_lines.push(
                                result_error(&value)
                                    .unwrap_or_else(|| tr(cx, "installFailedTitle")),
                            );
                        }
                        Some("cancelled") => {
                            self.install_lines.push(tr(cx, "installCancelled"));
                        }
                        Some("restart-required") => {
                            self.install_lines.push(tr(cx, "installDoneRestart"));
                        }
                        _ => {
                            self.install_lines.push(tr(cx, "installedTitle"));
                        }
                    }
                    self.install_request = None;
                    self.refresh(cx);
                    return;
                }
                Err(error) => self.install_lines.push(error),
            },
            "pluginManager/waitForInstall" => {
                if let Err(error) = result {
                    self.install_lines.push(error);
                }
                self.refresh(cx);
                return;
            }
            "pluginManager/listVersions" => {
                if let Some(package) = self.pending_versions.take() {
                    match result {
                        Ok(value) => {
                            self.versions.insert(package, value);
                        }
                        Err(error) => self.notice = Some(error),
                    }
                }
            }
            "pluginManager/updateBundle" => {
                match result {
                    Ok(value) => {
                        if let Some(error) = result_error(&value) {
                            self.notice = Some(error);
                        }
                    }
                    Err(error) => self.notice = Some(error),
                }
                self.refresh(cx);
                return;
            }
            _ => {}
        }
        cx.notify();
    }

    pub fn handle_host_event(&mut self, event: &str, args: &Value, cx: &mut Context<Self>) {
        match event {
            "plugin-manager/changed" => self.refresh(cx),
            "plugin-manager/install-log" => {
                let chunk = args
                    .as_array()
                    .and_then(|a| a.first())
                    .cloned()
                    .unwrap_or(Value::Null);
                let request = text(&chunk, "requestId").map(str::to_owned);
                if self.install_request.is_none() || request == self.install_request {
                    if let Some(line) = text(&chunk, "text") {
                        self.install_lines.push(line.to_owned());
                        cx.notify();
                    }
                }
            }
            "plugin-manager/install-state" | "plugin-manager/update-state" => {
                let state = args
                    .as_array()
                    .and_then(|a| a.first())
                    .cloned()
                    .unwrap_or(Value::Null);
                let request = text(&state, "requestId").map(str::to_owned);
                if self.install_request.is_none() || request == self.install_request {
                    if let Some(phase) = text(&state, "phase").or_else(|| text(&state, "step")) {
                        self.install_lines.push(phase.to_owned());
                        cx.notify();
                    }
                }
            }
            _ => {}
        }
    }

    fn set_bundle_enabled(&mut self, name: String, enabled: bool, cx: &mut Context<Self>) {
        self.busy.insert(name.clone(), true);
        self.call(
            "pluginManager/setBundleEnabled",
            json!({ "name": name, "enabled": enabled }),
        );
        cx.notify();
    }

    fn set_row_enabled(&mut self, id: String, enabled: bool, cx: &mut Context<Self>) {
        self.busy.insert(id.clone(), true);
        self.call(
            "pluginManager/setPluginEnabled",
            json!({ "id": id, "enabled": enabled }),
        );
        cx.notify();
    }

    fn run_install(&mut self, cx: &mut Context<Self>) {
        let spec = self
            .install_editor
            .read(cx)
            .draft()
            .text()
            .trim()
            .to_owned();
        if spec.is_empty() {
            return;
        }
        let request = uuid::Uuid::new_v4().to_string();
        self.install_request = Some(request.clone());
        self.pending_spec = Some(spec.clone());
        self.pending_builds.clear();
        self.install_lines.clear();
        self.install_lines.push(tr(cx, "installChecking"));
        self.call(
            "pluginManager/installBundle",
            json!({
                "spec": spec,
                "options": { "enabled": true, "requestId": request }
            }),
        );
        cx.notify();
    }

    fn approve_builds_and_retry(&mut self, cx: &mut Context<Self>) {
        let Some(spec) = self.pending_spec.clone() else {
            return;
        };
        if self.pending_builds.is_empty() {
            return;
        }
        let request = uuid::Uuid::new_v4().to_string();
        self.install_request = Some(request.clone());
        self.install_lines.push(tr(cx, "installChecking"));
        self.call(
            "pluginManager/installBundle",
            json!({
                "spec": spec,
                "options": {
                    "enabled": true,
                    "requestId": request,
                    "approvedBuilds": self.pending_builds,
                }
            }),
        );
        cx.notify();
    }

    fn cancel_install(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.install_request.clone() {
            self.call(
                "pluginManager/cancelInstall",
                json!({ "requestId": request }),
            );
            self.install_lines.push(tr(cx, "installCancelling"));
            cx.notify();
        }
    }

    fn check_versions(&mut self, package: String, cx: &mut Context<Self>) {
        self.pending_versions = Some(package.clone());
        self.call(
            "pluginManager/listVersions",
            json!({ "name": package, "options": {} }),
        );
        cx.notify();
    }

    fn update_bundle(&mut self, package: String, cx: &mut Context<Self>) {
        let version = self
            .versions
            .get(&package)
            .and_then(|versions| versions.get("versions"))
            .and_then(Value::as_array)
            .and_then(|versions| versions.first())
            .and_then(|version| text(version, "version"))
            .map(str::to_owned);
        let Some(version) = version else {
            self.check_versions(package, cx);
            return;
        };
        let request = uuid::Uuid::new_v4().to_string();
        self.call(
            "pluginManager/updateBundle",
            json!({
                "name": package,
                "version": version,
                "options": { "requestId": request }
            }),
        );
        cx.notify();
    }

    fn row_ui(&mut self, row: &Value, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let id = text(row, "entryId").unwrap_or_default().to_owned();
        let module = text(row, "moduleName").unwrap_or_default().to_owned();
        let name = localized(row.get("meta").and_then(|m| m.get("title")))
            .unwrap_or_else(|| module.clone());
        let enabled = row.get("enabled").and_then(Value::as_bool).unwrap_or(false);
        let click_id = id.clone();
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .py(px(5.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(name)
                    .text_color(p.alias_label_primary),
            )
            .child(
                div()
                    .id(SharedString::from(format!("plugin-row-toggle-{id}")))
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(p.alias_interactive_bg_hover)
                    .text_color(p.alias_label_primary)
                    .child(if enabled {
                        tr(cx, "disable")
                    } else {
                        tr(cx, "enable")
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_row_enabled(click_id.clone(), !enabled, cx);
                    })),
            )
    }

    fn bundle_ui(&mut self, bundle: &Value, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let name = text(bundle, "name").unwrap_or_default().to_owned();
        let meta_title = localized(bundle.get("meta").and_then(|m| m.get("title")));
        let description = localized(bundle.get("meta").and_then(|m| m.get("description")))
            .or_else(|| text(bundle, "description").map(str::to_owned));
        let title = meta_title.unwrap_or_else(|| name.clone());
        let enabled = bundle
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let removable = bundle
            .get("removable")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let updatable = bundle.get("update").is_some();
        let error = error_text(bundle);
        let expanded = self.selected.as_deref() == Some(name.as_str());
        let select_name = name.clone();
        let toggle_name = name.clone();
        let check_name = name.clone();
        let update_name = name.clone();
        let remove_name = name.clone();
        let rows: Vec<Value> = bundle
            .get("rows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(7.0))
            .w_full()
            .p(px(12.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(p.alias_interactive_bg_hover)
            .bg(p.alias_bg_layer_1)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.alias_label_primary)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(p.alias_label_secondary)
                                    .child(name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("plugin-select-{select_name}")))
                            .px(px(7.0))
                            .py(px(3.0))
                            .rounded(px(6.0))
                            .text_color(p.alias_label_secondary)
                            .child(if expanded {
                                tr(cx, "close")
                            } else {
                                tr(cx, "detailTitle")
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected =
                                    if this.selected.as_deref() == Some(select_name.as_str()) {
                                        None
                                    } else {
                                        Some(select_name.clone())
                                    };
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("plugin-toggle-{toggle_name}")))
                            .px(px(7.0))
                            .py(px(3.0))
                            .rounded(px(6.0))
                            .bg(if enabled {
                                p.alias_state_business_tertiary
                            } else {
                                p.alias_interactive_bg_hover
                            })
                            .text_color(p.alias_label_primary)
                            .child(if enabled {
                                tr(cx, "disable")
                            } else {
                                tr(cx, "enable")
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_bundle_enabled(toggle_name.clone(), !enabled, cx);
                            })),
                    ),
            );
        if let Some(description) = description {
            card = card.child(
                div()
                    .text_size(px(12.0))
                    .text_color(p.alias_label_secondary)
                    .child(description),
            );
        }
        if let Some(error) = error {
            card = card.child(
                div()
                    .text_size(px(12.0))
                    .text_color(p.alias_state_error_primary)
                    .child(error),
            );
        }
        card = card.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .when(updatable, |d| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("plugin-versions-{check_name}")))
                            .px(px(7.0))
                            .py(px(3.0))
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(p.alias_interactive_bg_hover)
                            .child(tr(cx, "versionsCheck"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.check_versions(check_name.clone(), cx)
                            })),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("plugin-update-{update_name}")))
                            .px(px(7.0))
                            .py(px(3.0))
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(p.alias_interactive_bg_hover)
                            .child(tr(cx, "update"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.update_bundle(update_name.clone(), cx)
                            })),
                    )
                })
                .when(removable, |d| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("plugin-remove-{remove_name}")))
                            .px(px(7.0))
                            .py(px(3.0))
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(p.alias_state_error_primary)
                            .text_color(p.alias_state_error_primary)
                            .child(tr(cx, "uninstall"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.confirm_remove = Some(remove_name.clone());
                                cx.notify();
                            })),
                    )
                }),
        );
        if let Some(versions) = self.versions.get(&name) {
            let version_rows = versions
                .get("versions")
                .and_then(Value::as_array)
                .map(|rows| {
                    rows.iter()
                        .filter_map(|v| text(v, "version"))
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_else(|| tr(cx, "versionsUnavailable"));
            card = card.child(
                div()
                    .text_size(px(11.0))
                    .text_color(p.alias_label_secondary)
                    .child(version_rows),
            );
        }
        if expanded {
            let mut details = div().flex().flex_col().pl(px(10.0)).child(
                div()
                    .text_size(px(11.0))
                    .text_color(p.alias_label_secondary)
                    .child(tr(cx, "partsTitle")),
            );
            for row in rows {
                let entry_id = text(&row, "entryId").map(str::to_owned);
                let mut joined = row.clone();
                if let Some(entry_id) = entry_id.as_ref() {
                    if let Some(entry) = self
                        .entries
                        .iter()
                        .find(|entry| text(entry, "entryId") == Some(entry_id))
                    {
                        if let Some(enabled) = entry.get("enabled").cloned() {
                            joined["enabled"] = enabled;
                        }
                        if entry.get("diagnostic").is_some() {
                            joined["diagnostic"] =
                                entry.get("diagnostic").cloned().unwrap_or(Value::Null);
                        }
                    }
                }
                details = details.child(self.row_ui(&joined, cx));
            }
            card = card.child(details);
        }
        card
    }
}

impl Render for PluginManagerSurface {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let mut list = div().flex().flex_col().gap(px(10.0)).w_full();
        if self.loading {
            list = list.child(
                div()
                    .text_color(p.alias_label_secondary)
                    .child(tr(cx, "detailLoading")),
            );
        }
        if let Some(error) = self.error.clone() {
            list = list.child(div().text_color(p.alias_state_error_primary).child(error));
        }
        if let Some(notice) = self.notice.clone() {
            list = list.child(div().text_color(p.alias_state_error_primary).child(notice));
        }
        if self.bundles.is_empty() && !self.loading {
            list = list.child(
                div()
                    .text_color(p.alias_label_secondary)
                    .child(tr(cx, "empty")),
            );
        }
        let bundles = self.bundles.clone();
        for bundle in &bundles {
            list = list.child(self.bundle_ui(bundle, cx));
        }
        let mut root = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(28.0))
            .py(px(18.0))
            .gap(px(14.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(20.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr(cx, "crumbRoot")),
                    )
                    .child(
                        div()
                            .id("plugin-refresh")
                            .px(px(9.0))
                            .py(px(5.0))
                            .rounded(px(7.0))
                            .border_1()
                            .border_color(p.alias_interactive_bg_hover)
                            .child(tr(cx, "refresh"))
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    )
                    .child(div().w(px(8.0)))
                    .child(
                        div()
                            .id("plugin-open-install")
                            .px(px(9.0))
                            .py(px(5.0))
                            .rounded(px(7.0))
                            .bg(p.alias_state_business_tertiary)
                            .child(tr(cx, "addPlugin"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.install_open = true;
                                cx.notify();
                            })),
                    ),
            )
            .child(div().flex_1().min_h_0().child(list));
        if self.install_open {
            let mut dialog = div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::rgba(0x00000088))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .w(px(560.0))
                        .p(px(16.0))
                        .rounded(px(12.0))
                        .bg(p.alias_bg_base)
                        .border_1()
                        .border_color(p.alias_interactive_bg_hover)
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tr(cx, "installTitle")),
                        )
                        .child(self.install_editor.clone())
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .id("plugin-install-cancel")
                                        .px(px(9.0))
                                        .py(px(5.0))
                                        .rounded(px(7.0))
                                        .child(tr(cx, "cancel"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.install_open = false;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .id("plugin-install-run")
                                        .px(px(9.0))
                                        .py(px(5.0))
                                        .rounded(px(7.0))
                                        .bg(p.alias_state_business_tertiary)
                                        .child(tr(cx, "install"))
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.run_install(cx)),
                                        ),
                                )
                                .when(!self.pending_builds.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .id("plugin-install-approve-builds")
                                            .px(px(9.0))
                                            .py(px(5.0))
                                            .rounded(px(7.0))
                                            .bg(p.alias_state_business_tertiary)
                                            .child(tr(cx, "installApproveAndRetry"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.approve_builds_and_retry(cx);
                                            })),
                                    )
                                })
                                .child(
                                    div()
                                        .id("plugin-install-abort")
                                        .px(px(9.0))
                                        .py(px(5.0))
                                        .rounded(px(7.0))
                                        .child(tr(cx, "installCancel"))
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.cancel_install(cx)),
                                        ),
                                ),
                        ),
                );
            if !self.install_lines.is_empty() {
                let lines = self.install_lines.join("\n");
                dialog = dialog.child(
                    div()
                        .absolute()
                        .bottom(px(24.0))
                        .right(px(24.0))
                        .w(px(520.0))
                        .max_h(px(220.0))
                        .p(px(12.0))
                        .rounded(px(10.0))
                        .bg(p.alias_bg_layer_1)
                        .border_1()
                        .border_color(p.alias_interactive_bg_hover)
                        .text_size(px(11.0))
                        .text_color(p.alias_label_secondary)
                        .child(lines),
                );
            }
            root = root.child(dialog);
        }
        if let Some(name) = self.confirm_remove.clone() {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(gpui::rgba(0x00000088))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .w(px(420.0))
                            .p(px(16.0))
                            .rounded(px(12.0))
                            .bg(p.alias_bg_base)
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(tr_with(
                                cx,
                                "confirmUninstallTitle",
                                &[("name", &name)],
                            )))
                            .child(
                                div()
                                    .text_color(p.alias_label_secondary)
                                    .child(tr(cx, "confirmUninstallDescription")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .id("plugin-remove-cancel")
                                            .px(px(9.0))
                                            .py(px(5.0))
                                            .child(tr(cx, "cancel"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.confirm_remove = None;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id("plugin-remove-confirm")
                                            .px(px(9.0))
                                            .py(px(5.0))
                                            .rounded(px(7.0))
                                            .bg(p.alias_state_error_primary)
                                            .child(tr(cx, "confirmUninstall"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.call(
                                                    "pluginManager/removeBundle",
                                                    json!({ "name": name }),
                                                );
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    ),
            );
        }
        root
    }
}
