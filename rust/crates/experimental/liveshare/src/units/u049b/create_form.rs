//! Owner share-create form state, ordered create flow, and native field rendering.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use async_trait::async_trait;
use dsh_ui_prelude::{
    ActiveTheme, FluentBuilder, Locale, div,
    gpui::{
        self, Animation, AnimationExt, AnyElement, AppContext, Context, Entity, EventEmitter,
        FocusHandle, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement,
        Render, SharedString, Styled, Subscription, Window,
    },
    px,
};

use crate::units::u049a::{
    ClientOwnerIdentityStatus, liveshare_t, may_create_share, read_session_mode,
};
use crate::units::u049d::{
    CreateShareRequest, CreatedShare, LiveshareError, SetShareCapabilitiesRequest,
    ShareCapabilities, ViewerPluginAccess, ViewerPluginPolicy, ViewerSessionMode,
};

use super::{
    OfferedPlugin, PluginAccess, ShareCapabilitiesPickerEvent, ShareCapabilitiesPickerView,
    selection_for_offered, walk_segment_index,
};

/// What the connectivity step established for the address in force.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayConnectivity {
    Idle,
    Testing,
    Ok,
    Unreachable,
}

/// What the permission step established for this host at that address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayPermission {
    Idle,
    Checking,
    Ok,
    Blocked,
    Warn,
}

/// What the Host reported about values the create request carried.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatedShareInfo {
    pub reported_mode: Option<ViewerSessionMode>,
    pub requested_mode: ViewerSessionMode,
    pub allows_fork: bool,
}

/// Whether the stored tier matched the requested tier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareModeOutcome {
    Granted,
    NotGranted,
}

/// Create-form values and control ids. Defaults are deliberately narrow and closed.
#[derive(Clone, Debug)]
pub struct ShareCreateFormState {
    pub busy: bool,
    pub session_mode: ViewerSessionMode,
    pub allows_fork: bool,
    pub plugin_access: PluginAccess,
    pub capabilities: Vec<ViewerPluginPolicy>,
    pub offered: Vec<OfferedPlugin>,
    pub mode_outcome: Option<ShareModeOutcome>,
    pub session_mode_control_id: String,
    pub capability_control_id: String,
}

impl Default for ShareCreateFormState {
    fn default() -> Self {
        Self {
            busy: false,
            session_mode: ViewerSessionMode::View,
            allows_fork: false,
            plugin_access: PluginAccess::None,
            capabilities: Vec::new(),
            offered: Vec::new(),
            mode_outcome: None,
            session_mode_control_id: "liveshare-create-mode".to_owned(),
            capability_control_id: "liveshare-create-capabilities".to_owned(),
        }
    }
}

/// A structured host refusal remains typed; a transport failure is the promise rejection branch.
#[derive(Clone, Debug, PartialEq)]
pub enum OwnerShareCallError {
    Refused(LiveshareError),
    Transport(String),
}

impl OwnerShareCallError {
    pub fn code(&self) -> Option<&str> {
        match self {
            Self::Refused(error) => Some(error.code.as_str()),
            Self::Transport(_) => None,
        }
    }
}

pub type OwnerShareCallResult<T> = Result<T, OwnerShareCallError>;

/// Narrow owner-share/client seam consumed by the create form. The native shell binds this
/// to the `liveshareShares` Remote; unit tests bind it to in-memory fakes. Every method is
/// part of the seam because the ordered flow owns connectivity, permission, creation,
/// capability publication, error reporting, and adoption in exactly that order.
#[async_trait]
pub trait ShareCreateEnvironment: Send + Sync {
    /// The line the identity state states when it refuses creation.
    fn identity_state_line(&self) -> String;
    /// State why create cannot run, or clear the error with an empty line.
    fn on_error(&self, message: String);
    /// Ask whether the address in force answers at all.
    async fn test_connectivity(&self) -> Result<bool, String>;
    /// Ask whether this host may publish at the address in force.
    async fn test_permission(&self) -> Result<bool, String>;
    /// Publish the Session through the owner host.
    async fn create_share(&self, request: CreateShareRequest)
    -> OwnerShareCallResult<CreatedShare>;
    /// Replace the created share's plugin endpoint policies.
    async fn set_capabilities(
        &self,
        request: SetShareCapabilitiesRequest,
    ) -> OwnerShareCallResult<ShareCapabilities>;
    /// Adopt the host-created record before a later listing confirms it.
    async fn on_created(&self, created: CreatedShare, info: CreatedShareInfo)
    -> Result<(), String>;
}

/// The create action's state and reentrancy guard, independent of any UI framework.
pub struct ShareCreateFormController {
    state: Arc<Mutex<ShareCreateFormState>>,
    creating: Arc<AtomicBool>,
}

impl Clone for ShareCreateFormController {
    fn clone(&self) -> Self {
        Self {
            state: self.state.clone(),
            creating: self.creating.clone(),
        }
    }
}

impl Default for ShareCreateFormController {
    fn default() -> Self {
        Self::new()
    }
}

impl ShareCreateFormController {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(ShareCreateFormState::default())),
            creating: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn snapshot(&self) -> ShareCreateFormState {
        self.state
            .lock()
            .expect("share create state poisoned")
            .clone()
    }

    pub fn update(&self, update: impl FnOnce(&mut ShareCreateFormState)) {
        update(&mut self.state.lock().expect("share create state poisoned"));
    }

    pub fn set_session_mode(&self, mode: ViewerSessionMode) {
        self.update(|state| state.session_mode = mode);
    }

    pub fn set_allows_fork(&self, value: bool) {
        self.update(|state| state.allows_fork = value);
    }

    pub fn set_plugin_access(&self, access: PluginAccess) {
        self.update(|state| state.plugin_access = access);
    }

    pub fn set_capabilities(&self, capabilities: Vec<ViewerPluginPolicy>) {
        self.update(|state| state.capabilities = capabilities);
    }

    pub fn is_creating(&self) -> bool {
        self.creating.load(Ordering::SeqCst)
    }

    fn finish(&self) {
        self.creating.store(false, Ordering::SeqCst);
        self.update(|state| state.busy = false);
    }

    /// Publish the Session through the host and adopt the created record.
    ///
    /// The checks are intentionally re-asked in order: an address that does not answer cannot be
    /// verified, and a registration the Relay refuses cannot be created. Capability publication is
    /// a second write; its failure leaves the created share adoptable while naming the retryable
    /// endpoint save.
    pub async fn create<E: ShareCreateEnvironment + ?Sized>(
        &self,
        environment: &E,
        session_id: &str,
        session_title: &str,
        connectivity: RelayConnectivity,
        permission: RelayPermission,
        owner_identity: &ClientOwnerIdentityStatus,
        locale: Locale,
    ) {
        // The guard is consulted first, as in the React hook, but the identity refusal happens
        // before the guard is raised: a refused click is not itself an in-flight create.
        if self.is_creating() {
            return;
        }
        if !may_create_share(owner_identity) {
            environment.on_error(environment.identity_state_line());
            return;
        }
        self.creating.store(true, Ordering::SeqCst);
        self.update(|state| state.busy = true);
        environment.on_error(String::new());

        if connectivity != RelayConnectivity::Ok {
            match environment.test_connectivity().await {
                Ok(true) => {}
                Ok(false) => {
                    self.finish();
                    return;
                }
                Err(_) => {
                    environment.on_error(liveshare_t(locale, "dialog.hostUnavailable", &[]));
                    self.finish();
                    return;
                }
            }
        }
        if !matches!(permission, RelayPermission::Ok | RelayPermission::Warn) {
            match environment.test_permission().await {
                Ok(true) => {}
                Ok(false) => {
                    self.finish();
                    return;
                }
                Err(_) => {
                    environment.on_error(liveshare_t(locale, "dialog.hostUnavailable", &[]));
                    self.finish();
                    return;
                }
            }
        }

        let snapshot = self.snapshot();
        let request = CreateShareRequest {
            session_id: session_id.to_owned(),
            session_title: Some(session_title.to_owned()),
            access_mode: None,
            ttl_minutes: None,
            allowed_subject_ids: None,
            allows_fork: Some(snapshot.allows_fork),
            session_mode: Some(snapshot.session_mode),
        };
        let created = match environment.create_share(request).await {
            Ok(created) => created,
            Err(error) => {
                let key = if error.code() == Some("liveshareShares/owner-state-held") {
                    "dialog.ownerStateHeld"
                } else {
                    "dialog.hostUnavailable"
                };
                environment.on_error(liveshare_t(locale, key, &[]));
                self.finish();
                return;
            }
        };

        let reported = read_session_mode(Some(created.session_mode.as_str()));
        self.update(|state| {
            state.mode_outcome = if reported == Some(state.session_mode) {
                Some(ShareModeOutcome::Granted)
            } else {
                Some(ShareModeOutcome::NotGranted)
            };
        });

        let selected = selection_for_offered(&snapshot.offered, &snapshot.capabilities);
        if !snapshot.offered.is_empty() && snapshot.plugin_access != ViewerPluginAccess::None {
            let capabilities = environment
                .set_capabilities(SetShareCapabilitiesRequest {
                    share_id: created.share_id.clone(),
                    viewer_plugin_access: Some(snapshot.plugin_access),
                    viewer_plugins: Some(selected),
                })
                .await;
            if capabilities.is_err() {
                environment.on_error(liveshare_t(locale, "dialog.capabilities.createFailed", &[]));
            }
        }

        let info = CreatedShareInfo {
            reported_mode: reported,
            requested_mode: snapshot.session_mode,
            allows_fork: snapshot.allows_fork,
        };
        if environment.on_created(created, info).await.is_err() {
            environment.on_error(liveshare_t(locale, "dialog.hostUnavailable", &[]));
        }
        self.finish();
    }
}

/// CSS `ease` (`cubic-bezier(0.25, 0.1, 0.25, 1)`), solved from time to progress.
fn css_ease(time: f32) -> f32 {
    fn cubic(t: f32, a: f32, b: f32) -> f32 {
        let inverse = 1.0 - t;
        3.0 * inverse * inverse * t * a + 3.0 * inverse * t * t * b + t * t * t
    }
    let time = time.clamp(0.0, 1.0);
    let mut low = 0.0;
    let mut high = 1.0;
    let mut t = time;
    for _ in 0..24 {
        t = (low + high) * 0.5;
        if cubic(t, 0.25, 0.25) < time {
            low = t;
        } else {
            high = t;
        }
    }
    cubic(t, 0.1, 1.0)
}

/// User intent emitted by the native create form. `CreateRequested` is emitted only by the
/// footer/action owner; this field view owns the permission values themselves.
#[derive(Clone, Debug, PartialEq)]
pub enum ShareCreateFormEvent {
    SessionModeChanged(ViewerSessionMode),
    AllowsForkChanged(bool),
    PluginAccessChanged(PluginAccess),
    CapabilitiesChanged(Vec<ViewerPluginPolicy>),
}

impl EventEmitter<ShareCreateFormEvent> for ShareCreateFormView {}

/// Native `ShareCreateForm` fields. Values remain controlled in this view; embedding shells
/// mirror them into the platform-neutral [`ShareCreateFormController`] through the events.
pub struct ShareCreateFormView {
    pub focus_handle: FocusHandle,
    pub session_mode_focus: FocusHandle,
    pub fork_focus: FocusHandle,
    /// Whether the platform requests reduced motion; the shell binds the OS/browser setting.
    pub reduced_motion: bool,
    allows_fork_interacted: bool,
    pub form: ShareCreateFormState,
    pub disabled: bool,
    pub locale: Locale,
    picker: Entity<ShareCapabilitiesPickerView>,
    _picker_events: Subscription,
}

impl ShareCreateFormView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let form = ShareCreateFormState::default();
        let picker = cx.new(|cx| {
            let mut picker =
                ShareCapabilitiesPickerView::new(cx, form.capability_control_id.clone());
            picker.access = form.plugin_access;
            picker.selection = form.capabilities.clone();
            picker.offered = form.offered.clone();
            picker
        });
        let subscription = cx.subscribe(&picker, |this, _picker, event, cx| {
            match event {
                ShareCapabilitiesPickerEvent::AccessChanged(access) => {
                    this.form.plugin_access = *access;
                    cx.emit(ShareCreateFormEvent::PluginAccessChanged(*access));
                }
                ShareCapabilitiesPickerEvent::SelectionChanged(selection) => {
                    this.form.capabilities = selection.clone();
                    cx.emit(ShareCreateFormEvent::CapabilitiesChanged(selection.clone()));
                }
            }
            cx.notify();
        });
        Self {
            focus_handle: cx.focus_handle(),
            session_mode_focus: cx.focus_handle(),
            fork_focus: cx.focus_handle(),
            reduced_motion: false,
            allows_fork_interacted: false,
            form,
            disabled: false,
            locale: Locale::detect(),
            picker,
            _picker_events: subscription,
        }
    }

    fn text(&self, key: &str) -> String {
        liveshare_t(self.locale, key, &[])
    }

    pub fn set_offered(&mut self, offered: Vec<OfferedPlugin>, cx: &mut Context<Self>) {
        self.form.offered = offered.clone();
        self.picker.update(cx, |picker, cx| {
            picker.offered = offered;
            cx.notify();
        });
        cx.notify();
    }

    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        self.disabled = disabled;
        let unavailable = disabled || self.form.busy;
        self.picker.update(cx, |picker, cx| {
            picker.disabled = unavailable;
            cx.notify();
        });
        cx.notify();
    }

    fn sync_picker(&self, cx: &mut Context<Self>) {
        let offered = self.form.offered.clone();
        let access = self.form.plugin_access;
        let selection = self.form.capabilities.clone();
        let disabled = self.disabled || self.form.busy;
        self.picker.update(cx, |picker, cx| {
            picker.offered = offered;
            picker.access = access;
            picker.selection = selection;
            picker.disabled = disabled;
            picker.locale = self.locale;
            cx.notify();
        });
    }

    pub fn set_session_mode(&mut self, mode: ViewerSessionMode, cx: &mut Context<Self>) {
        if self.disabled || self.form.busy || self.form.session_mode == mode {
            return;
        }
        self.form.session_mode = mode;
        cx.emit(ShareCreateFormEvent::SessionModeChanged(mode));
        cx.notify();
    }

    pub fn set_allows_fork(&mut self, value: bool, cx: &mut Context<Self>) {
        if self.disabled || self.form.busy || self.form.allows_fork == value {
            return;
        }
        self.form.allows_fork = value;
        self.allows_fork_interacted = true;
        cx.emit(ShareCreateFormEvent::AllowsForkChanged(value));
        cx.notify();
    }

    fn render_session_mode(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.theme().palette;
        let entity = cx.entity();
        let mut options = div()
            .id(SharedString::from(format!(
                "{}-tablist",
                self.form.session_mode_control_id
            )))
            .track_focus(&self.session_mode_focus)
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                let unavailable = view.disabled || view.form.busy;
                let selected = if view.form.session_mode == ViewerSessionMode::View {
                    0
                } else {
                    1
                };
                if let Some(target) =
                    walk_segment_index(2, |_| !unavailable, selected, event.keystroke.key.as_str())
                    && target != selected
                {
                    let mode = if target == 0 {
                        ViewerSessionMode::View
                    } else {
                        ViewerSessionMode::Write
                    };
                    view.set_session_mode(mode, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                } else if walk_segment_index(
                    2,
                    |_| !unavailable,
                    selected,
                    event.keystroke.key.as_str(),
                )
                .is_some()
                {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .flex()
            .items_center()
            .gap(px(2.0))
            .p(px(4.0))
            .rounded(px(8.0))
            .bg(palette.alias_interactive_bg_hover);
        for (mode, id, label) in [
            (
                ViewerSessionMode::View,
                "view",
                self.text("dialog.sessionMode.view"),
            ),
            (
                ViewerSessionMode::Write,
                "write",
                self.text("dialog.sessionMode.write"),
            ),
        ] {
            let active = self.form.session_mode == mode;
            let entity = entity.clone();
            options = options.child(
                div()
                    .id(SharedString::from(format!(
                        "{}-{id}",
                        self.form.session_mode_control_id
                    )))
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(28.0))
                    .px(px(16.0))
                    .rounded(px(6.0))
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .text_color(if active {
                        palette.alias_label_primary
                    } else {
                        palette.alias_label_secondary
                    })
                    .when(active, |tab| {
                        tab.bg(palette.alias_bg_layer_1)
                            .border(px(0.5))
                            .border_color(palette.alias_border_l2)
                    })
                    .when(self.disabled || self.form.busy, |tab| tab.opacity(0.4))
                    .when(!(self.disabled || self.form.busy), |tab| {
                        tab.cursor_pointer()
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                let _ =
                                    entity.update(cx, |view, cx| view.set_session_mode(mode, cx));
                            })
                    })
                    .child(label),
            );
        }
        options.into_any_element()
    }

    fn render_fork_switch(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.theme().palette;
        let entity = cx.entity();
        let checked = self.form.allows_fork;
        div()
            .id("liveshare-create-allows-fork")
            .track_focus(&self.fork_focus)
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | " ") {
                    let checked = view.form.allows_fork;
                    view.set_allows_fork(!checked, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .flex_none()
            .w(px(36.0))
            .h(px(20.0))
            .p(px(2.0))
            .rounded_full()
            .bg(if checked {
                palette.alias_brand_primary
            } else {
                palette.alias_border_l3
            })
            .when(self.disabled || self.form.busy, |switch| {
                switch.opacity(0.5)
            })
            .when(!(self.disabled || self.form.busy), |switch| {
                switch
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        let _ = entity.update(cx, |view, cx| view.set_allows_fork(!checked, cx));
                    })
            })
            .child({
                let thumb = div().size(px(16.0)).rounded_full().bg(if checked {
                    palette.alias_label_primary_foreground
                } else {
                    palette.alias_switch_thumb
                });
                if self.allows_fork_interacted && !self.reduced_motion {
                    let id = SharedString::from(format!("liveshare-create-fork-thumb-{checked}"));
                    thumb
                        .with_animation(
                            id,
                            Animation::new(Duration::from_millis(120)).with_easing(css_ease),
                            move |thumb, progress| {
                                let offset = if checked {
                                    16.0 * progress
                                } else {
                                    16.0 * (1.0 - progress)
                                };
                                thumb.ml(px(offset))
                            },
                        )
                        .into_any_element()
                } else {
                    thumb
                        .ml(if checked { px(16.0) } else { px(0.0) })
                        .into_any_element()
                }
            })
            .into_any_element()
    }
}

impl Render for ShareCreateFormView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_picker(cx);
        let palette = cx.theme().palette;
        let _unavailable = self.disabled || self.form.busy;
        let mode = self.form.session_mode;
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(16.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .text_size(px(13.0))
                                    .child(
                                        div()
                                            .flex_none()
                                            .whitespace_nowrap()
                                            .text_color(palette.alias_label_primary)
                                            .child(self.text("dialog.sessionMode")),
                                    )
                                    .child(self.render_session_mode(cx)),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(palette.alias_label_secondary)
                                    .child(self.text(match mode {
                                        ViewerSessionMode::View => "dialog.sessionMode.hint.view",
                                        ViewerSessionMode::Write => "dialog.sessionMode.hint.write",
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(palette.alias_label_primary)
                                    .child(self.text("dialog.ptcSandboxWarning")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .pt(px(14.0))
                            .border_t(px(0.5))
                            .border_color(palette.alias_border_l2)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .text_size(px(13.0))
                                    .child(
                                        div()
                                            .flex_none()
                                            .whitespace_nowrap()
                                            .text_color(palette.alias_label_primary)
                                            .child(self.text("dialog.allowsFork")),
                                    )
                                    .child(self.render_fork_switch(cx)),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(palette.alias_label_secondary)
                                    .child(self.text("dialog.allowsForkHint")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .pt(px(14.0))
                            .border_t(px(0.5))
                            .border_color(palette.alias_border_l2)
                            .when(self.form.offered.is_empty(), |block| {
                                block.child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(palette.alias_label_secondary)
                                        .child(self.text("dialog.capabilities.empty")),
                                )
                            })
                            .when(!self.form.offered.is_empty(), |block| {
                                block.child(self.picker.clone())
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .text_size(px(13.0))
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .text_color(palette.alias_label_primary)
                            .child(self.text("dialog.expiry")),
                    )
                    .child(
                        div()
                            .text_color(palette.alias_label_secondary)
                            .child(self.text("dialog.expiry.never")),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex as SyncMutex;

    use serde_json::json;

    use crate::units::u049a::{ClientOwnerIdentityState, unknown_owner_identity};
    use crate::units::u049d::{AccessMode, ShareAccess};

    use super::*;

    struct Env {
        errors: SyncMutex<Vec<String>>,
        created: SyncMutex<Vec<CreateShareRequest>>,
        capabilities: SyncMutex<Vec<SetShareCapabilitiesRequest>>,
        adopted: SyncMutex<Vec<(CreatedShare, CreatedShareInfo)>>,
        create_error: Option<OwnerShareCallError>,
        connectivity: bool,
        permission: bool,
    }

    impl Env {
        fn new() -> Self {
            Self {
                errors: SyncMutex::new(vec![]),
                created: SyncMutex::new(vec![]),
                capabilities: SyncMutex::new(vec![]),
                adopted: SyncMutex::new(vec![]),
                create_error: None,
                connectivity: true,
                permission: true,
            }
        }
    }

    fn created() -> CreatedShare {
        CreatedShare {
            link: "https://relay/s".into(),
            share_id: "share-1".into(),
            session_id: "session-1".into(),
            session_ids: vec!["session-1".into()],
            session_mode: ViewerSessionMode::View,
            access: ShareAccess {
                mode: AccessMode::Open,
                selected: vec![],
                deployment_allowed_subject_ids: vec![],
                share_allowed_subject_ids: vec![],
                broadened_by_deployment_subjects: false,
                identity_key_acl: false,
            },
        }
    }

    #[async_trait]
    impl ShareCreateEnvironment for Env {
        fn identity_state_line(&self) -> String {
            "identity refused".into()
        }
        fn on_error(&self, message: String) {
            self.errors.lock().unwrap().push(message);
        }
        async fn test_connectivity(&self) -> Result<bool, String> {
            Ok(self.connectivity)
        }
        async fn test_permission(&self) -> Result<bool, String> {
            Ok(self.permission)
        }
        async fn create_share(
            &self,
            request: CreateShareRequest,
        ) -> OwnerShareCallResult<CreatedShare> {
            self.created.lock().unwrap().push(request);
            match &self.create_error {
                Some(error) => Err(error.clone()),
                None => Ok(created()),
            }
        }
        async fn set_capabilities(
            &self,
            request: SetShareCapabilitiesRequest,
        ) -> OwnerShareCallResult<ShareCapabilities> {
            self.capabilities.lock().unwrap().push(request.clone());
            Ok(ShareCapabilities {
                share_id: request.share_id,
                viewer_plugin_access: request.viewer_plugin_access.unwrap_or_default(),
                viewer_plugins: request.viewer_plugins.unwrap_or_default(),
            })
        }
        async fn on_created(
            &self,
            created: CreatedShare,
            info: CreatedShareInfo,
        ) -> Result<(), String> {
            self.adopted.lock().unwrap().push((created, info));
            Ok(())
        }
    }

    fn verified() -> ClientOwnerIdentityStatus {
        let mut status = unknown_owner_identity();
        status.state = ClientOwnerIdentityState::Verified;
        status
    }

    #[tokio::test]
    async fn create_sends_narrow_defaults_and_adopts_host_answer() {
        let controller = ShareCreateFormController::new();
        let environment = Env::new();
        controller
            .create(
                &environment,
                "session-1",
                "Title",
                RelayConnectivity::Idle,
                RelayPermission::Idle,
                &verified(),
                Locale::En,
            )
            .await;
        let request = environment.created.lock().unwrap()[0].clone();
        assert_eq!(request.session_mode, Some(ViewerSessionMode::View));
        assert_eq!(request.allows_fork, Some(false));
        assert_eq!(request.session_title, Some("Title".into()));
        assert_eq!(environment.adopted.lock().unwrap().len(), 1);
        assert_eq!(
            controller.snapshot().mode_outcome,
            Some(ShareModeOutcome::Granted)
        );
        assert!(!controller.is_creating());
    }

    #[tokio::test]
    async fn refused_owner_state_uses_exact_copy_key_and_no_adoption() {
        let controller = ShareCreateFormController::new();
        let mut environment = Env::new();
        environment.create_error = Some(OwnerShareCallError::Refused(LiveshareError::new(
            "liveshareShares/owner-state-held",
            "held",
        )));
        controller
            .create(
                &environment,
                "session-1",
                "Title",
                RelayConnectivity::Ok,
                RelayPermission::Ok,
                &verified(),
                Locale::En,
            )
            .await;
        assert!(environment.adopted.lock().unwrap().is_empty());
        assert!(
            environment.errors.lock().unwrap().iter().any(
                |line| line.contains("另一个 DSH 进程") || line.contains("Another DSH process")
            )
        );
    }

    #[tokio::test]
    async fn unverified_identity_refuses_before_any_check_or_write() {
        let controller = ShareCreateFormController::new();
        let environment = Env::new();
        controller
            .create(
                &environment,
                "session-1",
                "Title",
                RelayConnectivity::Idle,
                RelayPermission::Idle,
                &unknown_owner_identity(),
                Locale::En,
            )
            .await;
        assert!(environment.created.lock().unwrap().is_empty());
        assert_eq!(
            environment
                .errors
                .lock()
                .unwrap()
                .last()
                .map(String::as_str),
            Some("identity refused")
        );
    }

    #[test]
    fn wire_shape_used_by_tests_stays_json_compatible() {
        assert_eq!(
            serde_json::to_value(created()).unwrap()["sessionMode"],
            json!("view")
        );
    }
}
