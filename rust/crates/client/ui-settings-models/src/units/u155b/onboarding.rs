use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::prelude::*,
    gpui::{
        self, App, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
        MouseButton, Render, Subscription, Window,
    },
    metrics::radius,
    px,
};

use super::{
    ApiKeyField, FieldChange, ModelsCopy, ModelsReply, api_key_failure,
    controls::{button, control, editor_footer, error, field, tooltip},
    copy::js_trim,
};

/// The shared Models joint snapshot's load phase.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ModelsStatus {
    Idle,
    Loading,
    Ready,
    Error,
}

/// One joined provider/settings/credentials record. Never carries a credential literal.
pub struct OnboardingProvider {
    pub provider: String,
    pub settings_ns: String,
    pub settings_path: Vec<String>,
    pub active: bool,
    pub account_available: bool,
    pub key_ref: Option<String>,
    pub credential: Option<OnboardingCredential>,
}

/// The write-only credential's public description.
pub struct OnboardingCredential {
    pub configured: bool,
    pub writable: bool,
}

/// The prompt's decision and the reason it cannot repair a configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnboardingReadiness {
    Loading,
    AdapterAbsent,
    ProviderReady,
    CredentialMissing,
    LoadFailed,
    ProviderInactive,
    CredentialsUnavailable,
    SettingsReadOnly,
    CredentialReadOnly,
}

pub fn onboarding_readiness(
    status: ModelsStatus,
    rows: &[OnboardingProvider],
    credential_error: bool,
    writable: bool,
) -> OnboardingReadiness {
    use OnboardingReadiness::*;
    if matches!(status, ModelsStatus::Idle | ModelsStatus::Loading) && rows.is_empty() {
        return Loading;
    }
    if status == ModelsStatus::Error {
        return LoadFailed;
    }
    if rows.iter().any(|row| {
        row.active
            && if row.provider == "deepseek-account" {
                row.account_available
            } else {
                row.key_ref.is_none()
                    || row
                        .credential
                        .as_ref()
                        .is_some_and(|credential| credential.configured)
            }
    }) {
        return ProviderReady;
    }
    let Some(row) = rows.iter().find(|row| {
        row.provider == "deepseek-official"
            && row.settings_ns == "llm-deepseek"
            && row.settings_path.is_empty()
    }) else {
        return AdapterAbsent;
    };
    if !row.active {
        return ProviderInactive;
    }
    let Some(credential) = row.credential.as_ref().filter(|_| !credential_error) else {
        return CredentialsUnavailable;
    };
    if !writable {
        return SettingsReadOnly;
    }
    if !credential.writable {
        return CredentialReadOnly;
    }
    CredentialMissing
}

/// The exact editable official adapter target from the Models join. The owner supplies the
/// resolved reference (configured or conventionally derived), and only the Host's masked preview.
#[derive(Clone)]
pub struct OfficialCredentialTarget {
    pub reference: String,
    pub auth_hints: Vec<String>,
    /// None if the saved key should not be displayed; Some(("", writable)) for a saved key without a preview.
    pub saved: Option<(String, bool)>,
    pub schema_path_resolved: bool,
    /// A refusal for the effective retry policy, if the owning schema exposes one.
    pub retry_failure: Option<String>,
}

/// Onboarding never uses a second provider directory. Its reload and credential calls go to
/// the settings owner's join and the regular write-only credentials service.
pub trait CredentialOnboardingHost {
    fn reload_models(&self);
    fn store_credential(&self, reference: String, value: String)
    -> ModelsReply<Result<(), String>>;
    fn remove_credential(&self, reference: String) -> ModelsReply<Result<(), String>>;
    /// The existing desktop-analytics hook; the adapter decides whether to publish this event.
    fn api_key_save_click(&self);
    /// The account plugin may contribute this slot. Its sign-in choice owns dialog chrome.
    fn sign_in_choice(
        &self,
        _complete: Rc<dyn Fn(&mut App)>,
        _use_api_key: Rc<dyn Fn(&mut Window, &mut App)>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<gpui::AnyView> {
        None
    }
}

#[derive(Clone, Copy)]
pub struct OnboardingComplete;

pub(crate) fn dialog_layer(
    content: impl IntoElement,
    width: f32,
    dismissible: bool,
    window: &Window,
    cx: &App,
    close: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let viewport = window.viewport_size();
    let p = cx.theme().palette;
    let compact = viewport.width <= px(560.);
    let close = Rc::new(close);
    let backdrop = close.clone();
    let panel = div()
        .id("models-dialog-panel")
        .w(px(width).min((viewport.width - px(32.)).max(px(0.))))
        .max_h((viewport.height - px(32.)).max(px(0.)))
        .overflow_y_scroll()
        .rounded(px(radius::PANEL))
        .p(px(if compact { 24. } else { 28. }))
        .bg(p.alias_bg_layer_2)
        .shadow(cx.theme().elevation_prominent(p.alias_border_l3))
        .text_color(p.alias_label_primary)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(content);
    let screen = div()
        .id("models-dialog-layer")
        .w(viewport.width)
        .h(viewport.height)
        .flex()
        .items_center()
        .justify_center()
        .bg(p.alias_bg_mask_1)
        .occlude()
        .tab_group()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            if dismissible {
                backdrop(window, cx);
            }
            cx.stop_propagation();
        })
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            match event.keystroke.key.as_str() {
                "escape" => {
                    if dismissible {
                        close(window, cx);
                    }
                }
                "tab" => {
                    if event.keystroke.modifiers.shift {
                        window.focus_prev();
                    } else {
                        window.focus_next();
                    }
                }
                _ => return,
            }
            cx.stop_propagation();
        })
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

/// Blocking onboarding chrome. The shell mounts it in its overlay seat and keeps the app
/// subtree inert while the step is visible (including keyboard commands and tab stops).
pub fn onboarding_modal(
    title: String,
    title_focus: Option<&FocusHandle>,
    body: impl IntoElement,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let mut title = div()
        .id("onboarding-title")
        .text_size(px(20.))
        .line_height(px(28.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .child(title);
    if let Some(focus) = title_focus {
        title = title.track_focus(focus);
    }
    dialog_layer(
        div().flex().flex_col().gap(px(8.)).child(title).child(body),
        600.,
        false,
        window,
        cx,
        |_, _| {},
    )
}

/// Official DeepSeek step. Captures automatic configuration at construction; explicit
/// requests bypass the sign-in choice and the usual provider-ready short circuit.
pub struct DeepSeekOnboardingDialog {
    host: Rc<dyn CredentialOnboardingHost>,
    automatic: bool,
    explicit: bool,
    use_key: bool,
    ready: OnboardingReadiness,
    target: Option<OfficialCredentialTarget>,
    choice: Option<gpui::AnyView>,
    choice_decided: bool,
    mounted_key: bool,
    load_requested: bool,
    finished: bool,
    key: Entity<ApiKeyField>,
    busy: bool,
    removed: bool,
    pending_removal: bool,
    failure: Option<String>,
    actions: [FocusHandle; 3],
    _key_subscription: Subscription,
}

impl EventEmitter<OnboardingComplete> for DeepSeekOnboardingDialog {}

impl DeepSeekOnboardingDialog {
    pub fn new(
        host: Rc<dyn CredentialOnboardingHost>,
        automatic: bool,
        explicit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let key = cx.new(|cx| ApiKeyField::new(window, cx));
        let subscription = cx.subscribe(&key, |view: &mut Self, input, event, cx| {
            match event {
                FieldChange::Changed => {
                    let empty = input.read(cx).value(cx).is_empty();
                    let saved = view.target.as_ref().and_then(|target| target.saved.clone());
                    if empty && let Some((preview, writable)) = saved {
                        view.pending_removal = writable;
                        if !writable {
                            cx.defer(move |cx| {
                                input.update(cx, |key, cx| {
                                    key.set_saved_preview(Some((preview, false)), cx)
                                })
                            });
                        }
                    } else {
                        view.pending_removal = false;
                    }
                }
                FieldChange::ClearSaved => view.pending_removal = true,
                _ => return,
            }
            view.failure = None;
            cx.notify();
        });
        Self {
            host,
            automatic,
            explicit,
            use_key: explicit,
            ready: OnboardingReadiness::Loading,
            target: None,
            choice: None,
            choice_decided: false,
            mounted_key: false,
            load_requested: false,
            finished: false,
            key,
            busy: false,
            removed: false,
            pending_removal: false,
            failure: None,
            actions: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            _key_subscription: subscription,
        }
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        if !self.finished {
            self.finished = true;
            cx.emit(OnboardingComplete);
            cx.notify();
        }
    }

    /// Feed this step from the same snapshot the Models page uses, beginning with Idle.
    pub fn update_snapshot(
        &mut self,
        status: ModelsStatus,
        readiness: OnboardingReadiness,
        target: Option<OfficialCredentialTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.finished {
            return;
        }
        if !self.automatic && !self.explicit {
            self.finish(cx);
            return;
        }
        if status == ModelsStatus::Idle && !self.load_requested {
            self.load_requested = true;
            self.host.reload_models();
        }
        if status != ModelsStatus::Idle {
            self.load_requested = false;
        }
        self.ready = readiness;
        self.target = target;
        match readiness {
            OnboardingReadiness::Loading | OnboardingReadiness::CredentialMissing => {}
            OnboardingReadiness::ProviderReady if self.explicit => {}
            _ => {
                self.finish(cx);
                return;
            }
        }
        if !self.choice_decided && !self.use_key && self.visible() {
            self.choice_decided = true;
            let complete = cx.weak_entity();
            let key = cx.weak_entity();
            self.choice = self.host.sign_in_choice(
                Rc::new(move |cx| {
                    let _ = complete.update(cx, |view, cx| view.finish(cx));
                }),
                Rc::new(move |window, cx| {
                    let _ = key.update(cx, |view, cx| {
                        view.use_key = true;
                        view.choice = None;
                        view.focus_key(window, cx);
                        cx.notify();
                    });
                }),
                window,
                cx,
            );
        }
        if self.visible() && self.choice.is_none() {
            self.focus_key(window, cx);
        }
        cx.notify();
    }

    /// The overlay owner should suppress shell focus and commands exactly while this is true.
    pub fn visible(&self) -> bool {
        !self.finished
            && self.target.is_some()
            && matches!(
                self.ready,
                OnboardingReadiness::ProviderReady | OnboardingReadiness::CredentialMissing
            )
    }

    fn focus_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.mounted_key {
            self.mounted_key = true;
            let preview = self.target.as_ref().and_then(|target| target.saved.clone());
            self.key
                .update(cx, |key, cx| key.set_saved_preview(preview, cx));
            let focus = self.key.read(cx).focus_handle(cx);
            window.defer(cx, move |window, _| focus.focus(window));
        }
    }

    fn key_failure(&self, cx: &App) -> Option<&'static str> {
        let draft = self.key.read(cx).value(cx);
        if !draft.is_empty() && js_trim(draft).is_empty() {
            Some("keyRequired")
        } else {
            api_key_failure(draft)
        }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.target.as_ref() else {
            return;
        };
        let value = js_trim(self.key.read(cx).value(cx)).to_owned();
        if self.busy
            || value.is_empty()
            || self.key_failure(cx).is_some()
            || target.retry_failure.is_some()
            || !target.schema_path_resolved
        {
            return;
        }
        self.host.api_key_save_click();
        let reference = target.reference.clone();
        let host = self.host.clone();
        let remove = self.pending_removal && !self.removed;
        self.busy = true;
        self.failure = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = async {
                if remove {
                    host.remove_credential(reference.clone()).await?;
                    let _ = view.update(cx, |view, _| view.removed = true);
                }
                host.store_credential(reference, value).await
            }
            .await;
            let _ = view.update(cx, |view, cx| {
                view.busy = false;
                match result {
                    Ok(()) => {
                        view.pending_removal = false;
                        view.removed = false;
                        view.key
                            .update(cx, |key, cx| key.set_saved_preview(None, cx));
                        view.host.reload_models();
                    }
                    Err(error) => view.failure = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for DeepSeekOnboardingDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div();
        if !self.visible() {
            return root;
        }
        if let Some(choice) = &self.choice {
            return root.child(choice.clone());
        }
        let Some(target) = &self.target else {
            return root;
        };
        let p = cx.theme().palette;
        let copy = ModelsCopy::current(cx);
        let compact = window.viewport_size().width <= px(560.);
        let description = div()
            .text_size(px(14.))
            .line_height(px(24.))
            .text_color(p.alias_label_secondary)
            .child(copy.text("onboardingDescription"));
        let mut editor = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .py(px(14.))
            .px(px(16.))
            .rounded(px(radius::LG))
            .bg(p.alias_bg_module_platform)
            .mt(px(if compact { 20. } else { 24. }));
        if target.schema_path_resolved {
            let failure = self.key_failure(cx);
            self.key.update(cx, |key, cx| {
                key.configure(
                    copy.text("keyPlaceholder"),
                    self.busy || self.removed,
                    failure.is_some(),
                    cx,
                )
            });
            let mut key_label = field(copy.text("keyInput"), self.key.clone(), cx);
            if !target.auth_hints.is_empty() {
                let tip = copy
                    .text("keyHelp")
                    .replacen("{env}", &target.auth_hints.join(" / "), 1);
                let help = tooltip(
                    control(
                        copy.text("authHelp"),
                        &self.actions[2],
                        false,
                        cx,
                        |_, _| {},
                    )
                    .size(px(16.))
                    .rounded(px(radius::PILL))
                    .border(px(0.5))
                    .border_color(p.alias_border_l3)
                    .text_color(p.alias_label_tertiary)
                    .text_size(px(10.))
                    .child("?"),
                    tip,
                );
                key_label = key_label
                    .relative()
                    .child(help.absolute().top(px(1.)).left(px(68.)));
            }
            if let Some(key) = failure {
                key_label = key_label.child(error(copy.text(key), cx));
            }
            editor = editor.child(key_label);
            if let Some(message) = self.failure.as_ref().or(target.retry_failure.as_ref()) {
                editor = editor.child(error(message.clone(), cx));
            }
            let cancel = cx.weak_entity();
            let submit = cx.weak_entity();
            let disabled = self.busy
                || failure.is_some()
                || target.retry_failure.is_some()
                || js_trim(self.key.read(cx).value(cx)).is_empty();
            editor = editor.child(editor_footer(
                copy,
                (
                    if self.removed {
                        "close"
                    } else {
                        "onboardingLater"
                    },
                    "onboardingSave",
                    "onboardingSaving",
                ),
                self.busy,
                disabled,
                [
                    (
                        &self.actions[0],
                        Rc::new(move |_, cx| {
                            let _ = cancel.update(cx, |view, cx| view.finish(cx));
                        }),
                    ),
                    (
                        &self.actions[1],
                        Rc::new(move |_, cx| {
                            let _ = submit.update(cx, |view, cx| view.submit(cx));
                        }),
                    ),
                ],
                cx,
            ));
        } else {
            editor = editor.child(error(
                format!(
                    "deepseek-official: {}",
                    copy.text("settingsPathUnresolvable")
                ),
                cx,
            ));
        }
        root = root.child(onboarding_modal(
            copy.text("onboardingTitle"),
            None,
            div().child(description).child(editor),
            window,
            cx,
        ));
        root
    }
}

/// The welcome notice persists only this exact version in the user settings scope.
pub const WELCOME_NAMESPACE: &str = "ui-settings-general";
pub const WELCOME_ACK_FIELD: &str = "welcomeNoticeVersion";
pub const WELCOME_VERSION: &str = "2026-09-28.1";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WelcomeStatus {
    Idle,
    Loading,
    Ready,
    Saving,
    Error,
}

/// Owner of the General settings scope. Acknowledge must resolve after the recovery read,
/// returning true only if the exact version is now durable.
pub trait WelcomeNoticeHost {
    fn load(&self);
    fn acknowledge(&self, namespace: &str, path: &str, version: &str) -> ModelsReply<bool>;
}

pub struct WelcomeNotice {
    host: Rc<dyn WelcomeNoticeHost>,
    status: WelcomeStatus,
    finished: bool,
    load_requested: bool,
    focus_requested: bool,
    title: FocusHandle,
    action: FocusHandle,
}

impl EventEmitter<OnboardingComplete> for WelcomeNotice {}

impl WelcomeNotice {
    pub fn new(host: Rc<dyn WelcomeNoticeHost>, cx: &mut Context<Self>) -> Self {
        Self {
            host,
            status: WelcomeStatus::Idle,
            finished: false,
            load_requested: false,
            focus_requested: false,
            title: cx.focus_handle(),
            action: cx.focus_handle().tab_stop(true),
        }
    }

    pub fn visible(&self) -> bool {
        !self.finished && !matches!(self.status, WelcomeStatus::Idle | WelcomeStatus::Loading)
    }

    pub fn update_snapshot(
        &mut self,
        status: WelcomeStatus,
        acknowledged_version: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.finished {
            return;
        }
        if acknowledged_version == Some(WELCOME_VERSION) {
            self.finish(cx);
            return;
        }
        if self.status != WelcomeStatus::Saving {
            self.status = status;
        }
        if self.status == WelcomeStatus::Idle && !self.load_requested {
            self.load_requested = true;
            self.host.load();
        }
        if self.visible() && !self.focus_requested {
            self.focus_requested = true;
            let focus = self.title.clone();
            window.defer(cx, move |window, _| focus.focus(window));
        }
        cx.notify();
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        if !self.finished {
            self.finished = true;
            cx.emit(OnboardingComplete);
            cx.notify();
        }
    }

    fn acknowledge(&mut self, cx: &mut Context<Self>) {
        if !self.visible() || self.status == WelcomeStatus::Saving {
            return;
        }
        self.status = WelcomeStatus::Saving;
        cx.notify();
        let host = self.host.clone();
        cx.spawn(async move |view, cx| {
            let acknowledged = host
                .acknowledge(WELCOME_NAMESPACE, WELCOME_ACK_FIELD, WELCOME_VERSION)
                .await;
            let _ = view.update(cx, |view, cx| {
                if acknowledged {
                    view.finish(cx);
                } else {
                    view.status = WelcomeStatus::Error;
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

impl Render for WelcomeNotice {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div();
        if !self.visible() {
            return root;
        }
        let p = cx.theme().palette;
        let copy = ModelsCopy::current(cx);
        let paragraphs = copy.text("welcomeBody");
        let mut body = div().child(
            div()
                .flex()
                .flex_col()
                .gap(px(12.))
                .text_size(px(14.))
                .line_height(px(24.))
                .text_color(p.alias_label_secondary)
                .children(paragraphs.split("\n\n").map(|s| div().child(s.to_owned()))),
        );
        if self.status == WelcomeStatus::Error {
            body = body.child(
                div()
                    .mt(px(16.))
                    .text_size(px(14.))
                    .line_height(px(22.))
                    .text_color(p.alias_state_error_primary)
                    .child(copy.text("welcomeError")),
            );
        }
        let weak = cx.weak_entity();
        let small = window.viewport_size().width <= px(560.);
        body = body.child(
            div().flex().justify_end().mt(px(24.)).child(
                button(
                    copy.text("welcomeContinue"),
                    &self.action,
                    self.status == WelcomeStatus::Saving,
                    true,
                    cx,
                    move |_, cx| {
                        let _ = weak.update(cx, |view, cx| view.acknowledge(cx));
                    },
                )
                .min_w(px(120.))
                .when(small, |button| button.w_full()),
            ),
        );
        root = root.child(onboarding_modal(
            copy.text("welcomeTitle"),
            Some(&self.title),
            body,
            window,
            cx,
        ));
        root
    }
}
