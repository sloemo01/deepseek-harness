//! Native owner-side LiveShare share dialog state and GPUI presentation.
//!
//! This is the Rust/GPUI counterpart of `client/ShareDialog.tsx` and
//! `client/ShareDialog.module.css`.  Host operations remain outside the view behind the
//! emitted action seam; status precedence, unsaved-close behavior, copy, layout dimensions,
//! spacing, colors, and permission editing semantics follow the TypeScript source.

use dsh_ui_prelude::{
    ActiveTheme, FluentBuilder, Locale, div,
    gpui::{
        self, AnyElement, ClipboardItem, Context, EventEmitter, FocusHandle, InteractiveElement,
        IntoElement, KeyDownEvent, MouseButton, ParentElement, Render, SharedString,
        StatefulInteractiveElement, Styled, StyledImage, Window,
    },
    icon, px,
};

use crate::units::u049a::{
    ClientOwnerIdentityState, ClientOwnerIdentityStatus, ShareCreateFormModel, identity_state_line,
    liveshare_t, may_create_share, read_owner_identity, unknown_owner_identity,
};
use crate::units::u049d::{
    OwnerIdentityRequest, ShareCapabilityGroup, ViewerPluginAccess, ViewerPluginPolicy,
    ViewerSessionMode, identity_subject_label,
};
use crate::units::u058c::{
    OwnerSharesClient, RelayConnectivity, RelayPermission, ShareRelayAddressController,
};

use super::owner_login::{OwnerLoginFailure, OwnerLoginPhase};
use super::share_edit::{
    PluginExposure, ShareEditController, endpoint_selected, selection_for_offered,
    set_endpoint_selected, set_plugin_exposure,
};

/// One sign-in attempt's state, or nothing while no attempt was started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnerLoginAttempt {
    pub phase: OwnerLoginPhase,
    pub failure: Option<OwnerLoginFailure>,
}

/// What the host reported about the fork/mode opt-in after creation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionModeOutcome {
    Granted,
    NotGranted,
}

/// Result of a close request after unsaved-change arbitration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareCloseDecision {
    Close,
    WarnDiscard,
    CreatingIgnored,
}

/// Status severity, corresponding exactly to the source CSS class selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareStatusTone {
    Description,
    Ok,
    Warn,
    Fail,
}

/// Platform-neutral state composed by `LiveshareShareDialog`.
pub struct ShareDialogController {
    pub session_id: String,
    pub session_title: String,
    pub link: String,
    pub error: String,
    pub copied: bool,
    pub relay: ShareRelayAddressController,
    pub owner_identity: ClientOwnerIdentityStatus,
    pub login: Option<OwnerLoginAttempt>,
    pub edit: ShareEditController,
    pub form: ShareCreateFormModel,
    pub create_capabilities: Vec<ViewerPluginPolicy>,
    pub mode_outcome: Option<SessionModeOutcome>,
    pub locale: Locale,
}

impl ShareDialogController {
    pub fn new(
        session_id: impl Into<String>,
        session_title: impl Into<String>,
        default_relay: impl Into<String>,
        locale: Locale,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            session_title: session_title.into(),
            link: String::new(),
            error: String::new(),
            copied: false,
            relay: ShareRelayAddressController::new(default_relay, locale),
            owner_identity: unknown_owner_identity(),
            login: None,
            edit: ShareEditController::new(locale),
            form: ShareCreateFormModel::default(),
            create_capabilities: Vec::new(),
            mode_outcome: None,
            locale,
        }
    }

    pub fn t(&self, key: &str) -> String {
        liveshare_t(self.locale, key, &[])
    }

    pub fn t_with(&self, key: &str, args: &[(&str, &str)]) -> String {
        liveshare_t(self.locale, key, args)
    }

    /// Apply host-listed links adopted by the edit controller.  The dialog's own rule is first
    /// link wins: an explicitly created link is never replaced by a later poll.
    pub fn drain_edit_links(&mut self) {
        while let Some(link) = self.edit.take_link_adoption() {
            if self.link.is_empty() {
                self.link = link;
            }
        }
    }

    /// Re-read identity for the address in force using the same unknown-on-failure rule as the
    /// source hook.
    pub async fn refresh_identity(&mut self, shares: &dyn OwnerSharesClient) {
        let Some(relay) = self.relay.effective_relay().map(str::to_owned) else {
            return;
        };
        if self.owner_identity.relay != relay {
            self.owner_identity = unknown_owner_identity();
            self.owner_identity.relay = relay.clone();
        }
        let request = OwnerIdentityRequest {
            relay: Some(relay.clone()),
        };
        self.owner_identity = match shares.identity(request).await {
            Ok(status) => match serde_json::to_value(status) {
                Ok(value) => read_owner_identity(Some(&value), &relay),
                Err(_) => ClientOwnerIdentityStatus {
                    state: ClientOwnerIdentityState::Unknown,
                    relay,
                    display_name: None,
                    avatar_url: None,
                    subject_id: None,
                    expires_at: None,
                    renewed: false,
                },
            },
            Err(_) => ClientOwnerIdentityStatus {
                state: ClientOwnerIdentityState::Unknown,
                relay,
                display_name: None,
                avatar_url: None,
                subject_id: None,
                expires_at: None,
                renewed: false,
            },
        };
    }

    pub fn login_busy(&self) -> bool {
        self.login.is_some_and(|login| {
            !matches!(
                login.phase,
                OwnerLoginPhase::Failed | OwnerLoginPhase::Verified
            )
        })
    }

    pub fn needs_verification(&self) -> bool {
        matches!(
            self.owner_identity.state,
            ClientOwnerIdentityState::Expired
                | ClientOwnerIdentityState::Unverified
                | ClientOwnerIdentityState::RelayChanged
        )
    }

    pub fn identity_name(&self) -> String {
        if let Some(name) = &self.owner_identity.display_name {
            return name.clone();
        }
        self.owner_identity
            .subject_id
            .as_deref()
            .map(identity_subject_label)
            .unwrap_or_default()
    }

    pub fn identity_state_line(&self) -> String {
        identity_state_line(self.locale, &self.owner_identity)
    }

    pub fn identity_tooltip(&self) -> Option<String> {
        if self.owner_identity.state != ClientOwnerIdentityState::Verified {
            return None;
        }
        let expires = self.owner_identity.expires_at.as_deref()?;
        let expiry = self.t_with("dialog.identity.expires", &[("time", expires)]);
        Some(if self.owner_identity.renewed {
            format!("{} · {}", expiry, self.t("dialog.identity.renewed"))
        } else {
            expiry
        })
    }

    /// Copy for the phase of the attempt in flight, and the reason a failed one states.
    pub fn login_line(&self, phase: OwnerLoginPhase, failure: Option<OwnerLoginFailure>) -> String {
        if phase == OwnerLoginPhase::Opening {
            return self.t("dialog.identity.loginOpening");
        }
        if phase == OwnerLoginPhase::Waiting {
            return self.t("dialog.identity.loginWaiting");
        }
        if phase == OwnerLoginPhase::Verifying {
            return self.t("dialog.identity.loginVerifying");
        }
        let key = match failure {
            Some(OwnerLoginFailure::Cancelled) => "dialog.identity.loginCancelled",
            Some(OwnerLoginFailure::Expired) => "dialog.identity.loginExpired",
            Some(OwnerLoginFailure::Mismatch) => "dialog.identity.loginMismatch",
            Some(OwnerLoginFailure::Replayed) => "dialog.identity.loginReplayed",
            Some(OwnerLoginFailure::Unavailable) => "dialog.identity.loginUnavailable",
            Some(OwnerLoginFailure::Blocked) => "dialog.identity.loginBlocked",
            _ => "dialog.identity.loginFailed",
        };
        self.t(key)
    }

    pub fn can_configure(&self) -> bool {
        may_create_share(&self.owner_identity)
    }

    /// The sign-in attempt whose phase outranks the flow's own status line.
    pub fn active_login(&self) -> Option<OwnerLoginAttempt> {
        let login = self.login?;
        if login.phase == OwnerLoginPhase::Verified
            || !self.relay.named()
            || self.relay.draft_unsaved()
        {
            None
        } else {
            Some(login)
        }
    }

    /// The one status line, in the source's exact precedence: login, address, connectivity,
    /// identity, then publish permission.
    pub fn status_line(&self) -> String {
        if let Some(attempt) = self.active_login() {
            return self.login_line(attempt.phase, attempt.failure);
        }
        if !self.relay.named() || self.relay.draft_unsaved() {
            return if self.relay.draft_unsaved() {
                self.t("dialog.relayUnsavedHint")
            } else {
                self.t("dialog.addressHint")
            };
        }
        if self.relay.reverify {
            return self.t("dialog.relayReverify");
        }
        if self.relay.connectivity == RelayConnectivity::Testing {
            return self.t("dialog.connectivityChecking");
        }
        if self.relay.connectivity == RelayConnectivity::Unreachable {
            return self.relay.connectivity_error.clone();
        }
        if self.relay.connectivity != RelayConnectivity::Ok {
            return self.t("dialog.connectivityChecking");
        }
        if !self.can_configure() {
            return self.identity_state_line();
        }
        if self.relay.permission == RelayPermission::Checking {
            return self.t("dialog.permissionChecking");
        }
        if matches!(
            self.relay.permission,
            RelayPermission::Blocked | RelayPermission::Warn
        ) {
            return self.relay.permission_error.clone();
        }
        if self.relay.permission == RelayPermission::Ok {
            return self.t("dialog.permissionOk");
        }
        self.t("dialog.permissionPending")
    }

    pub fn status_tone(&self) -> ShareStatusTone {
        if let Some(attempt) = self.active_login() {
            return if attempt.phase == OwnerLoginPhase::Failed {
                ShareStatusTone::Warn
            } else {
                ShareStatusTone::Description
            };
        }
        if !self.relay.named() || self.relay.draft_unsaved() || self.relay.reverify {
            return if self.relay.reverify {
                ShareStatusTone::Warn
            } else {
                ShareStatusTone::Description
            };
        }
        if self.relay.connectivity == RelayConnectivity::Unreachable {
            return ShareStatusTone::Fail;
        }
        if self.relay.connectivity != RelayConnectivity::Ok {
            return ShareStatusTone::Description;
        }
        if !self.can_configure() {
            return ShareStatusTone::Warn;
        }
        match self.relay.permission {
            RelayPermission::Blocked => ShareStatusTone::Fail,
            RelayPermission::Warn => ShareStatusTone::Warn,
            RelayPermission::Ok => ShareStatusTone::Ok,
            _ => ShareStatusTone::Description,
        }
    }

    /// A started sign-in failure is the only status announced as an alert.
    pub fn status_alerts(&self) -> bool {
        self.active_login()
            .is_some_and(|attempt| attempt.phase == OwnerLoginPhase::Failed)
    }

    pub fn create_blocked_reason(&self) -> Option<String> {
        if !self.relay.named() || self.relay.draft_unsaved() {
            return Some(self.t("dialog.addressHint"));
        }
        if self.relay.connectivity == RelayConnectivity::Unreachable {
            return Some(self.relay.connectivity_error.clone());
        }
        if !self.can_configure() {
            return Some(self.identity_state_line());
        }
        if self.relay.permission == RelayPermission::Blocked {
            return Some(self.relay.permission_error.clone());
        }
        None
    }

    /// Sign-in may run only at a saved address that answers.
    pub fn may_verify(&self) -> bool {
        self.relay.named()
            && !self.relay.draft_unsaved()
            && self.relay.connectivity == RelayConnectivity::Ok
    }

    /// Whether the automatic publish-permission probe should now start.
    pub fn should_test_permission(&self) -> bool {
        self.relay.connectivity == RelayConnectivity::Ok
            && self.owner_identity.state == ClientOwnerIdentityState::Verified
            && self.relay.permission == RelayPermission::Idle
    }

    /// Record clipboard completion exactly as the source does.
    pub fn copy_finished(&mut self, ok: bool) {
        self.copied = ok;
        self.error = if ok {
            String::new()
        } else {
            self.t("dialog.copyFailed")
        };
    }

    pub fn request_close(&mut self, is_creating: bool) -> ShareCloseDecision {
        if is_creating {
            return ShareCloseDecision::CreatingIgnored;
        }
        if self.edit.dirty() && !self.edit.discard_warned {
            self.edit.warn_discard();
            return ShareCloseDecision::WarnDiscard;
        }
        ShareCloseDecision::Close
    }
}

/// User-visible action emitted by the native surface.  Integration owns asynchronous host calls,
/// clipboard writes, browser-popup creation, and modal placement.
#[derive(Clone, Debug, PartialEq)]
pub enum LiveshareShareDialogAction {
    Close,
    Done,
    Manage,
    Create,
    SavePermissions,
    CopyLink,
    BeginLogin,
    RefreshIdentity,
    SaveRelay {
        relay: String,
    },
    EditRelay {
        relay: String,
    },
    PickCreateMode {
        mode: ViewerSessionMode,
    },
    PickCreateFork {
        value: bool,
    },
    PickEditMode {
        mode: ViewerSessionMode,
    },
    PickEditFork {
        value: bool,
    },
    PickPluginAccess {
        create: bool,
        access: ViewerPluginAccess,
    },
    PickCapabilities {
        create: bool,
        capabilities: Vec<ViewerPluginPolicy>,
    },
    ClearExpiry,
}

impl EventEmitter<LiveshareShareDialogAction> for LiveshareShareDialogView {}

/// GPUI view of the exact owner share dialog.  The view is native throughout: no DOM, browser,
/// React, or embedded web runtime participates in rendering.
pub struct LiveshareShareDialogView {
    pub focus_handle: FocusHandle,
    pub relay_focus: FocusHandle,
    pub controller: ShareDialogController,
    pub has_manage: bool,
    pub creating: bool,
    _relay_focus_events: [gpui::Subscription; 1],
}

impl LiveshareShareDialogView {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        session_id: impl Into<String>,
        session_title: impl Into<String>,
        default_relay: impl Into<String>,
        locale: Locale,
    ) -> Self {
        let relay_focus = cx.focus_handle().tab_stop(true);
        let relay_blur = cx.on_blur(&relay_focus, window, |view, _, cx| {
            let relay = view.controller.relay.draft.clone();
            if relay.trim() != ""
                && (!view.controller.relay.named() || view.controller.relay.draft_unsaved())
            {
                Self::emit_action(cx, LiveshareShareDialogAction::SaveRelay { relay });
            }
        });
        Self {
            focus_handle: cx.focus_handle(),
            relay_focus,
            controller: ShareDialogController::new(
                session_id,
                session_title,
                default_relay,
                locale,
            ),
            has_manage: true,
            creating: false,
            _relay_focus_events: [relay_blur],
        }
    }

    fn text(&self, key: &str) -> String {
        self.controller.t(key)
    }

    fn emit_action(cx: &mut Context<Self>, action: LiveshareShareDialogAction) {
        cx.emit(action);
        cx.notify();
    }

    fn relay_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.controller.relay.busy || event.is_held {
            return;
        }
        let key = event.keystroke.key.as_str();
        if key == "enter" {
            cx.stop_propagation();
            let relay = self.controller.relay.draft.clone();
            Self::emit_action(cx, LiveshareShareDialogAction::SaveRelay { relay });
            return;
        }
        if key == "backspace" {
            let mut draft = self.controller.relay.draft.clone();
            draft.pop();
            self.controller.relay.edit_draft(draft.clone());
            cx.emit(LiveshareShareDialogAction::EditRelay { relay: draft });
            cx.notify();
            return;
        }
        if let Some(chars) = &event.keystroke.key_char {
            let mut draft = self.controller.relay.draft.clone();
            draft.push_str(chars);
            self.controller.relay.edit_draft(draft.clone());
            cx.emit(LiveshareShareDialogAction::EditRelay { relay: draft });
            cx.notify();
        }
    }

    fn render_segmented(
        &self,
        cx: &mut Context<Self>,
        id_prefix: String,
        options: Vec<(
            String,
            bool,
            Box<dyn Fn(&mut Self, &mut Context<Self>) + 'static>,
        )>,
        disabled: bool,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let mut row = div().flex().items_center().gap(px(4.0));
        for (index, (label, selected, action)) in options.into_iter().enumerate() {
            let entity = cx.entity();
            row = row.child(
                div()
                    .id(gpui::SharedString::from(format!("{id_prefix}-{index}")))
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(24.0))
                    .px(px(10.0))
                    .rounded(px(12.0))
                    .border(px(0.5))
                    .border_color(if selected {
                        p.alias_brand_primary
                    } else {
                        p.alias_border_l2
                    })
                    .bg(if selected {
                        p.alias_bg_layer_2
                    } else {
                        p.alias_bg_layer_1
                    })
                    .text_size(px(12.0))
                    .text_color(if selected {
                        p.alias_label_primary
                    } else {
                        p.alias_label_secondary
                    })
                    .when(!disabled, |control| {
                        control.cursor_pointer().on_mouse_down(
                            MouseButton::Left,
                            move |_, _, cx| {
                                let action = &action;
                                let _ = entity.update(cx, |view, cx| {
                                    action(view, cx);
                                    cx.notify();
                                });
                            },
                        )
                    })
                    .child(label),
            );
        }
        row.into_any_element()
    }

    fn render_session_permission(
        &self,
        create: bool,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let mode = if create {
            Some(self.controller.form.session_mode)
        } else {
            self.controller.edit.share_mode()
        };
        let allows_fork = if create {
            self.controller.form.allows_fork
        } else {
            self.controller.edit.share_fork()
        };
        let view_label = self.text("dialog.sessionMode.view");
        let write_label = self.text("dialog.sessionMode.write");
        let controls = self.render_segmented(
            cx,
            if create {
                "liveshare-create-mode".to_owned()
            } else {
                "liveshare-edit-mode".to_owned()
            },
            vec![
                (
                    view_label,
                    mode == Some(ViewerSessionMode::View),
                    Box::new(move |view: &mut Self, cx: &mut Context<Self>| {
                        if create {
                            view.controller.form.session_mode = ViewerSessionMode::View;
                            Self::emit_action(
                                cx,
                                LiveshareShareDialogAction::PickCreateMode {
                                    mode: ViewerSessionMode::View,
                                },
                            );
                        } else {
                            view.controller.edit.pick_mode(ViewerSessionMode::View);
                            Self::emit_action(
                                cx,
                                LiveshareShareDialogAction::PickEditMode {
                                    mode: ViewerSessionMode::View,
                                },
                            );
                        }
                    }) as Box<dyn Fn(&mut Self, &mut Context<Self>)>,
                ),
                (
                    write_label,
                    mode == Some(ViewerSessionMode::Write),
                    Box::new(move |view: &mut Self, cx: &mut Context<Self>| {
                        if create {
                            view.controller.form.session_mode = ViewerSessionMode::Write;
                            Self::emit_action(
                                cx,
                                LiveshareShareDialogAction::PickCreateMode {
                                    mode: ViewerSessionMode::Write,
                                },
                            );
                        } else {
                            view.controller.edit.pick_mode(ViewerSessionMode::Write);
                            Self::emit_action(
                                cx,
                                LiveshareShareDialogAction::PickEditMode {
                                    mode: ViewerSessionMode::Write,
                                },
                            );
                        }
                    }) as Box<dyn Fn(&mut Self, &mut Context<Self>)>,
                ),
            ],
            disabled,
        );
        let fork_entity = cx.entity();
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
                                    .text_color(p.alias_label_primary)
                                    .whitespace_nowrap()
                                    .child(self.text("dialog.sessionMode")),
                            )
                            .child(if mode.is_none() {
                                div()
                                    .text_size(px(12.0))
                                    .text_color(p.alias_state_warn_primary)
                                    .child(self.text("dialog.permissions.modeUnsupported"))
                                    .into_any_element()
                            } else {
                                controls
                            }),
                    )
                    .when_some(mode, |block, mode| {
                        block.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.alias_label_secondary)
                                .child(self.text(match mode {
                                    ViewerSessionMode::View => "dialog.sessionMode.hint.view",
                                    ViewerSessionMode::Write => "dialog.sessionMode.hint.write",
                                })),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(p.alias_label_primary)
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
                    .border_color(p.alias_border_l2)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(p.alias_label_primary)
                                    .child(self.text("dialog.allowsFork")),
                            )
                            .child(
                                div()
                                    .w(px(36.0))
                                    .h(px(20.0))
                                    .rounded_full()
                                    .border(px(0.5))
                                    .border_color(p.alias_border_l2)
                                    .bg(if allows_fork {
                                        p.alias_brand_primary
                                    } else {
                                        p.alias_bg_layer_1
                                    })
                                    .when(!disabled, |switch| {
                                        switch.cursor_pointer().on_mouse_down(
                                            MouseButton::Left,
                                            move |_, _, cx| {
                                                let _ = fork_entity.update(cx, |view, cx| {
                                                    let next = !allows_fork;
                                                    if create {
                                                        view.controller.form.allows_fork = next;
                                                        Self::emit_action(cx, LiveshareShareDialogAction::PickCreateFork { value: next });
                                                    } else {
                                                        view.controller.edit.pick_fork(next);
                                                        Self::emit_action(cx, LiveshareShareDialogAction::PickEditFork { value: next });
                                                    }
                                                });
                                            },
                                        )
                                    })
                                    .child(
                                        div()
                                            .size(px(14.0))
                                            .mt(px(2.0))
                                            .ml(if allows_fork { px(18.0) } else { px(2.0) })
                                            .rounded_full()
                                            .bg(p.alias_bg_layer_1),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(p.alias_label_secondary)
                            .child(self.text("dialog.allowsForkHint")),
                    ),
            )
            .child(self.render_capabilities(create, disabled, cx))
            .into_any_element()
    }

    fn render_capabilities(
        &self,
        create: bool,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let offered: Vec<ShareCapabilityGroup> = self
            .controller
            .edit
            .offered
            .iter()
            .filter(|group| !group.endpoints.is_empty())
            .cloned()
            .collect();
        if offered.is_empty() {
            return div()
                .text_size(px(12.0))
                .text_color(p.alias_label_secondary)
                .child(self.text("dialog.capabilities.empty"))
                .into_any_element();
        }
        let access = if create {
            self.controller.form.plugin_access
        } else {
            self.controller.edit.plugin_access()
        };
        let selection = if create {
            selection_for_offered(&offered, &self.controller.create_capabilities)
        } else {
            self.controller.edit.capabilities()
        };
        let access_control = self.render_segmented(
            cx,
            "liveshare-capability-access".to_owned(),
            [
                ("dialog.capabilities.global.none", ViewerPluginAccess::None),
                (
                    "dialog.capabilities.global.custom",
                    ViewerPluginAccess::Custom,
                ),
                ("dialog.capabilities.global.all", ViewerPluginAccess::All),
            ]
            .into_iter()
            .map(|(key, value)| {
                let label = self.text(key);
                (
                    label,
                    access == value,
                    Box::new(move |view: &mut Self, cx: &mut Context<Self>| {
                        if create {
                            view.controller.form.plugin_access = value;
                            if value != ViewerPluginAccess::Custom {
                                view.controller.create_capabilities.clear();
                            }
                        } else {
                            view.controller.edit.pick_plugin_access(value);
                            if value != ViewerPluginAccess::Custom {
                                view.controller.edit.pick_capabilities(Vec::new());
                            }
                        }
                        Self::emit_action(
                            cx,
                            LiveshareShareDialogAction::PickPluginAccess {
                                create,
                                access: value,
                            },
                        );
                    }) as Box<dyn Fn(&mut Self, &mut Context<Self>)>,
                )
            })
            .collect(),
            disabled,
        );
        let mut section = div().flex().flex_col().gap(px(8.0)).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(p.alias_label_primary)
                        .child(self.text("dialog.capabilities.global")),
                )
                .child(access_control),
        );
        if access == ViewerPluginAccess::Custom {
            let mut list = div()
                .id("liveshare-plugin-list-scroll")
                .flex()
                .flex_col()
                .gap(px(8.0))
                .max_h(px(260.0))
                .overflow_y_scroll()
                .pr(px(4.0));
            for group in offered.clone() {
                let exposure = selection
                    .iter()
                    .find(|policy| policy.plugin == group.plugin)
                    .map(|policy| policy.mode);
                let exposure = match exposure {
                    None | Some(crate::units::u049d::ViewerPluginPolicyMode::None) => {
                        PluginExposure::None
                    }
                    Some(crate::units::u049d::ViewerPluginPolicyMode::All) => PluginExposure::All,
                    Some(crate::units::u049d::ViewerPluginPolicyMode::Selected) => {
                        PluginExposure::Partial
                    }
                };
                let plugin_name = plugin_display_name(&group, self.controller.locale);
                let plugin_for_pick = group.plugin.clone();
                let plugin_control = self.render_segmented(
                    cx,
                    format!("liveshare-capability-plugin-{}", group.plugin),
                    [
                        ("dialog.capabilities.tier.none", PluginExposure::None),
                        ("dialog.capabilities.tier.all", PluginExposure::All),
                        ("dialog.capabilities.partial", PluginExposure::Partial),
                    ]
                    .into_iter()
                    .map(|(key, value)| {
                        let label = self.text(key);
                        let offered_now = offered.clone();
                        let current = selection.clone();
                        let plugin = plugin_for_pick.clone();
                        (
                            label,
                            exposure == value,
                            Box::new(move |view: &mut Self, cx: &mut Context<Self>| {
                                let policies =
                                    set_plugin_exposure(&offered_now, &current, &plugin, value);
                                let access = if policies.is_empty() {
                                    ViewerPluginAccess::None
                                } else {
                                    ViewerPluginAccess::Custom
                                };
                                if create {
                                    view.controller.form.plugin_access = access;
                                    view.controller.create_capabilities = policies.clone();
                                } else {
                                    view.controller.edit.pick_plugin_access(access);
                                    view.controller.edit.pick_capabilities(policies.clone());
                                }
                                Self::emit_action(
                                    cx,
                                    LiveshareShareDialogAction::PickCapabilities {
                                        create,
                                        capabilities: policies,
                                    },
                                );
                            })
                                as Box<dyn Fn(&mut Self, &mut Context<Self>)>,
                        )
                    })
                    .collect(),
                    disabled,
                );
                let mut plugin_block = div().flex().flex_col().gap(px(4.0)).child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(p.alias_label_primary)
                                .child(plugin_name.clone()),
                        )
                        .child(plugin_control),
                );
                if exposure == PluginExposure::Partial {
                    let mut methods = div()
                        .id(SharedString::from(format!(
                            "liveshare-methods-scroll-{}",
                            group.plugin
                        )))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .max_h(px(180.0))
                        .overflow_y_scroll()
                        .pl(px(8.0));
                    for endpoint in &group.endpoints {
                        let checked =
                            endpoint_selected(&offered, &selection, &group.plugin, endpoint);
                        let endpoint_name = endpoint.clone();
                        let endpoint_label =
                            endpoint.rsplit('/').next().unwrap_or(endpoint).to_owned();
                        let description = group
                            .descriptions
                            .as_ref()
                            .and_then(|descriptions| descriptions.get(endpoint))
                            .cloned()
                            .unwrap_or_default();
                        let offered_now = offered.clone();
                        let current = selection.clone();
                        let plugin = group.plugin.clone();
                        let entity = cx.entity();
                        methods = methods.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .size(px(14.0))
                                                .rounded(px(3.0))
                                                .border(px(0.5))
                                                .border_color(if checked { p.alias_brand_primary } else { p.alias_border_l2 })
                                                .bg(if checked { p.alias_brand_primary } else { p.alias_bg_layer_1 })
                                                .when(!disabled, |checkbox| {
                                                    checkbox.cursor_pointer().on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                                        let policies = set_endpoint_selected(&offered_now, &current, &plugin, &endpoint_name, !checked);
                                                        let _ = entity.update(cx, |view, cx| {
                                                            if create {
                                                                view.controller.create_capabilities = policies.clone();
                                                            } else {
                                                                view.controller.edit.pick_capabilities(policies.clone());
                                                            }
                                                            Self::emit_action(cx, LiveshareShareDialogAction::PickCapabilities { create, capabilities: policies });
                                                        });
                                                    })
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .text_color(p.alias_label_primary)
                                                .child(endpoint_label),
                                        ),
                                )
                                .child(
                                    div()
                                        .ml(px(24.0))
                                        .text_size(px(11.0))
                                        .line_height(px(15.0))
                                        .text_color(p.alias_label_secondary)
                                        .child(description),
                                ),
                        );
                    }
                    plugin_block = plugin_block.child(methods);
                }
                list = list.child(plugin_block);
            }
            section = section.child(list);
        }
        section.into_any_element()
    }

    fn render_edit_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette;
        let edit = &self.controller.edit;
        let clear_entity = cx.entity();
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.render_session_permission(false, edit.save_busy, cx))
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
                            .text_color(p.alias_label_primary)
                            .child(self.text("dialog.expiry")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(13.0))
                            .text_color(p.alias_label_secondary)
                            .child(match edit.expiry_date() {
                                None => self.text("dialog.expiry.never"),
                                Some(date) => self
                                    .controller
                                    .t_with("dialog.expiry.until", &[("time", &date)]),
                            }),
                    )
                    .when(edit.stored_expires_at.is_some(), |row| {
                        row.child(
                            div()
                                .px(px(8.0))
                                .h(px(24.0))
                                .rounded(px(6.0))
                                .flex()
                                .items_center()
                                .text_size(px(12.0))
                                .text_color(p.alias_label_secondary)
                                .when(!edit.save_busy, |button| {
                                    button.cursor_pointer().on_mouse_down(
                                        MouseButton::Left,
                                        move |_, _, cx| {
                                            let _ = clear_entity.update(cx, |view, cx| {
                                                view.controller.edit.clear_expiry();
                                                Self::emit_action(
                                                    cx,
                                                    LiveshareShareDialogAction::ClearExpiry,
                                                );
                                            });
                                        },
                                    )
                                })
                                .child(self.text("dialog.expiry.clear")),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(p.alias_label_secondary)
                            .child(self.text("dialog.linkSharing")),
                    )
                    .child(match edit.access {
                        None => div()
                            .text_size(px(13.0))
                            .text_color(p.alias_label_secondary)
                            .child(self.text("dialog.accessUnavailable"))
                            .into_any_element(),
                        Some(access) => {
                            let mut access_block = div().flex().flex_col().gap(px(4.0)).child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(p.alias_label_secondary)
                                    .child(self.text(
                                        if access.mode == crate::units::u049d::AccessMode::Selected
                                        {
                                            "dialog.mode.selected"
                                        } else {
                                            "dialog.mode.open"
                                        },
                                    )),
                            );
                            if access.mode == crate::units::u049d::AccessMode::Selected {
                                let count = access.selected_count.to_string();
                                access_block = access_block
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .text_color(p.alias_label_secondary)
                                            .child(self.controller.t_with(
                                                "dialog.selectedCount",
                                                &[("count", &count)],
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(p.alias_state_warn_primary)
                                            .child(self.text("dialog.selectedRetired")),
                                    );
                            }
                            if access.deployment_count > 0 {
                                let count = access.deployment_count.to_string();
                                access_block = access_block.child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(p.alias_state_warn_primary)
                                        .child(self.controller.t_with(
                                            "dialog.deploymentAccess",
                                            &[("count", &count)],
                                        )),
                                );
                            }
                            access_block.into_any_element()
                        }
                    }),
            );
        if !edit.save_notice.is_empty() {
            panel = panel.child(
                div()
                    .text_size(px(12.0))
                    .text_color(p.alias_state_success_primary)
                    .child(edit.save_notice.clone()),
            );
        }
        if !edit.save_error.is_empty() {
            panel = panel.child(
                div()
                    .text_size(px(12.0))
                    .text_color(p.alias_state_error_primary)
                    .child(edit.save_error.clone()),
            );
        }
        panel.into_any_element()
    }
}

/// Product display-name rule for one offered plugin.
pub fn plugin_display_name(group: &ShareCapabilityGroup, locale: Locale) -> String {
    let language = locale.code();
    if let Some(titles) = &group.titles {
        if let Some(localized) = titles.get(language).filter(|title| !title.is_empty()) {
            return localized.clone();
        }
        let english = titles.get("en").filter(|title| !title.is_empty());
        let package_segment = group
            .package
            .as_deref()
            .and_then(|package| package.split('/').next_back());
        let package_words = package_segment.map(|segment| {
            segment
                .strip_prefix("dsh-")
                .or_else(|| segment.strip_prefix("experimental-"))
                .unwrap_or(segment)
        });
        if let Some(english) = english
            && Some(english.as_str()) != package_segment
            && Some(english.as_str()) != package_words
        {
            return english.clone();
        }
    }
    humanize_plugin_name(
        group
            .package
            .as_deref()
            .and_then(|package| package.split('/').next_back())
            .unwrap_or(&group.plugin),
    )
}

fn humanize_plugin_name(value: &str) -> String {
    let segment = value.rsplit('/').next().unwrap_or(value);
    let mut words = segment
        .strip_prefix("dsh-")
        .or_else(|| segment.strip_prefix("experimental-"))
        .unwrap_or(segment)
        .replace(['-', '_'], " ");
    let mut human = String::new();
    let mut chars = words.drain(..).peekable();
    while let Some(ch) = chars.next() {
        if ch.is_uppercase()
            && chars.peek().is_some_and(|next| next.is_lowercase())
            && !human.ends_with(' ')
            && !human.is_empty()
        {
            human.push(' ');
        }
        human.push(ch.to_ascii_lowercase());
    }
    if human.is_empty() {
        return value.to_owned();
    }
    let mut chars = human.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => human,
    }
}

impl Render for LiveshareShareDialogView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.controller.drain_edit_links();
        let p = cx.theme().palette;
        let entity = cx.entity();
        let close_entity = entity.clone();
        let manage_entity = entity.clone();
        let copy_entity = entity.clone();
        let login_entity = entity.clone();
        let refresh_entity = entity.clone();
        let cancel_entity = entity.clone();
        let create_entity = entity.clone();
        let done_entity = entity.clone();
        let save_entity = entity.clone();
        let relay_focus = self.relay_focus.clone();
        let controller = &self.controller;
        let link_exists = !controller.link.is_empty();
        let relay_unsaved = controller.relay.draft_unsaved();
        let busy = controller.form.busy;
        let can_configure = controller.can_configure();
        let may_verify = controller.may_verify();
        let login_busy = controller.login_busy();
        let status_color = match controller.status_tone() {
            ShareStatusTone::Description => p.alias_label_secondary,
            ShareStatusTone::Ok => p.alias_state_success_primary,
            ShareStatusTone::Warn => p.alias_state_warn_primary,
            ShareStatusTone::Fail => p.alias_state_error_primary,
        };
        let create_enabled = !(busy
            || controller.relay.testing()
            || !controller.relay.named()
            || relay_unsaved
            || controller.relay.connectivity == RelayConnectivity::Unreachable
            || controller.relay.permission == RelayPermission::Blocked
            || !may_create_share(&controller.owner_identity));
        let edit_dirty = controller.edit.dirty();
        let save_enabled =
            edit_dirty && !controller.edit.save_busy && controller.edit.editable_share.is_some();

        div()
            .track_focus(&self.focus_handle)
            .key_context("LiveshareShareDialog")
            .w(px(520.0))
            .max_w_full()
            .max_h_full()
            .flex()
            .flex_col()
            .rounded(px(12.0))
            .border(px(0.5))
            .border_color(p.alias_border_l1)
            .bg(p.alias_bg_layer_1)
            .text_color(p.alias_label_primary)
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(16.0))
                    .pt(px(14.0))
                    .pb(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(self.text("dialog.title")),
                            )
                            .child(
                                div()
                                    .max_w(px(280.0))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_size(px(12.0))
                                    .text_color(p.alias_label_secondary)
                                    .child(controller.session_title.clone()),
                            ),
                    )
                    .child(
                        div()
                            .size(px(22.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(p.alias_label_secondary)
                            .child(icon("question-outline").size(14.0)),
                    )
                    .child(div().flex_1())
                    .when(self.has_manage, |header| {
                        header.child(
                            div()
                                .px(px(4.0))
                                .py(px(4.0))
                                .rounded(px(6.0))
                                .text_size(px(12.0))
                                .text_color(p.alias_label_secondary)
                                .when(!busy, |button| {
                                    button.cursor_pointer().on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                        let _ = manage_entity.update(cx, |_, cx| {
                                            Self::emit_action(cx, LiveshareShareDialogAction::Manage);
                                        });
                                    })
                                })
                                .child(self.text("dialog.manage")),
                        )
                    })
                    .child(
                        div()
                            .size(px(24.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(p.alias_label_secondary)
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                let _ = close_entity.update(cx, |view, cx| {
                                    match view.controller.request_close(view.creating) {
                                        ShareCloseDecision::Close => Self::emit_action(cx, LiveshareShareDialogAction::Close),
                                        ShareCloseDecision::WarnDiscard => cx.notify(),
                                        ShareCloseDecision::CreatingIgnored => {}
                                    }
                                });
                            })
                            .child(icon("close-outline").size(14.0)),
                    ),
            )
            .child(
                div()
                    .id("liveshare-share-dialog-scroll")
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .px(px(16.0))
                    .pb(px(4.0))
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(p.alias_label_secondary)
                                    .child(self.text("dialog.relay")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .track_focus(&self.relay_focus)
                                            .key_context("LiveshareRelayInput")
                                            .id("liveshare-relay-input")
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .h(px(28.0))
                                            .px(px(8.0))
                                            .rounded(px(6.0))
                                            .border(px(0.5))
                                            .border_color(p.alias_border_l2)
                                            .bg(if controller.relay.busy { p.alias_bg_layer_2 } else { p.alias_bg_layer_1 })
                                            .text_size(px(13.0))
                                            .text_color(if controller.relay.draft.is_empty() { p.alias_label_tertiary } else { p.alias_label_primary })
                                            .cursor_pointer()
                                            .on_mouse_down(MouseButton::Left, move |_, window, _| {
                                                window.focus(&relay_focus);
                                            })
                                            .on_key_down(cx.listener(Self::relay_key_down))
                                            .child(if controller.relay.draft.is_empty() {
                                                self.text("dialog.relayUnset")
                                            } else {
                                                controller.relay.draft.clone()
                                            }),
                                    ),
                            )
                            .when(relay_unsaved, |field| {
                                field.child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(p.alias_label_secondary)
                                        .child(self.text("dialog.relayUnsavedHint")),
                                )
                            })
                            .when(!controller.relay.error.is_empty(), |field| {
                                field.child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(p.alias_state_error_primary)
                                        .child(controller.relay.error.clone()),
                                )
                            }),
                    )
                    .when(link_exists, |body| {
                        body.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(p.alias_label_secondary)
                                        .child(self.text("dialog.shareLink")),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .h(px(28.0))
                                                .px(px(8.0))
                                                .rounded(px(6.0))
                                                .border(px(0.5))
                                                .border_color(p.alias_border_l2)
                                                .text_size(px(13.0))
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .child(controller.link.clone()),
                                        )
                                        .child(
                                            div()
                                                .h(px(28.0))
                                                .px(px(12.0))
                                                .rounded(px(8.0))
                                                .border(px(0.5))
                                                .border_color(p.alias_border_l2)
                                                .flex()
                                                .items_center()
                                                .text_size(px(13.0))
                                                .cursor_pointer()
                                                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                                    let _ = copy_entity.update(cx, |view, cx| {
                                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                                            view.controller.link.clone(),
                                                        ));
                                                        view.controller.copy_finished(true);
                                                        Self::emit_action(cx, LiveshareShareDialogAction::CopyLink);
                                                    });
                                                })
                                                .child(if controller.copied { self.text("dialog.copied") } else { self.text("dialog.copy") }),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(p.alias_label_secondary)
                                        .child(self.text("dialog.linkHelp")),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .min_h(px(24.0))
                            .when(controller.owner_identity.state == ClientOwnerIdentityState::Verified, |row| {
                                row.when_some(controller.owner_identity.avatar_url.clone(), |row, avatar| {
                                    row.child(
                                        div()
                                            .size(px(20.0))
                                            .rounded_full()
                                            .bg(p.alias_bg_layer_2)
                                            .overflow_hidden()
                                            .child(
                                                gpui::img(avatar)
                                                    .size(px(20.0))
                                                    .object_fit(gpui::ObjectFit::Cover),
                                            ),
                                    )
                                })
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .text_color(p.alias_label_primary)
                                        .child(controller.identity_name()),
                                )
                                .child(div().flex_1())
                                .child(
                                    div()
                                        .px(px(4.0))
                                        .py(px(4.0))
                                        .rounded(px(6.0))
                                        .text_size(px(12.0))
                                        .text_color(p.alias_label_secondary)
                                        .when(!(busy || login_busy || !may_verify), |button| {
                                            let click_entity = login_entity.clone();
                                            button.cursor_pointer().on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                                let _ = click_entity.update(cx, |_, cx| {
                                                    Self::emit_action(cx, LiveshareShareDialogAction::BeginLogin);
                                                });
                                            })
                                        })
                                        .child(self.text("dialog.identity.reverify")),
                                )
                            })
                            .when(controller.owner_identity.state != ClientOwnerIdentityState::Verified, |row| {
                                row.when(controller.needs_verification(), |row| {
                                    row.child(
                                        div()
                                            .h(px(24.0))
                                            .px(px(10.0))
                                            .rounded(px(8.0))
                                            .flex()
                                            .items_center()
                                            .bg(if busy || login_busy || !may_verify { p.alias_bg_layer_2 } else { p.alias_brand_primary })
                                            .text_size(px(12.0))
                                            .text_color(if busy || login_busy || !may_verify { p.alias_label_tertiary } else { gpui::rgb(0xffffff) })
                                            .when(!(busy || login_busy || !may_verify), |button| {
                                                let click_entity = login_entity.clone();
                                                button.cursor_pointer().on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                                    let _ = click_entity.update(cx, |_, cx| {
                                                        Self::emit_action(cx, LiveshareShareDialogAction::BeginLogin);
                                                    });
                                                })
                                            })
                                            .child(self.text("dialog.identity.verify")),
                                    )
                                })
                                .when(!controller.needs_verification() && controller.owner_identity.state == ClientOwnerIdentityState::Unknown, |row| {
                                    row.child(
                                        div()
                                            .h(px(24.0))
                                            .px(px(10.0))
                                            .rounded(px(8.0))
                                            .text_size(px(12.0))
                                            .text_color(p.alias_label_secondary)
                                            .when(!(busy || !may_verify), |button| {
                                                button.cursor_pointer().on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                                    let _ = refresh_entity.update(cx, |_, cx| {
                                                        Self::emit_action(cx, LiveshareShareDialogAction::RefreshIdentity);
                                                    });
                                                })
                                            })
                                            .child(self.text("dialog.identity.retry")),
                                    )
                                })
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(status_color)
                            .child(controller.status_line()),
                    )
                    .when(!link_exists, |body| {
                        body.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(14.0))
                                .child(self.render_session_permission(true, !can_configure || busy, cx))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(12.0))
                                        .text_size(px(13.0))
                                        .child(
                                            div()
                                                .text_color(p.alias_label_primary)
                                                .child(self.text("dialog.expiry")),
                                        )
                                        .child(
                                            div()
                                                .text_color(p.alias_label_secondary)
                                                .child(self.text("dialog.expiry.never")),
                                        ),
                                ),
                        )
                    })
                    .when(link_exists, |body| body.child(self.render_edit_panel(cx)))
                    .when(controller.mode_outcome == Some(SessionModeOutcome::NotGranted), |body| {
                        body.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.alias_state_warn_primary)
                                .child(self.text("dialog.sessionMode.notGranted")),
                        )
                    })
                    .when(!controller.error.is_empty(), |body| {
                        body.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.alias_state_error_primary)
                                .child(controller.error.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .pt(px(12.0))
                    .pb(px(16.0))
                    .when(!link_exists, |footer| {
                        footer
                            .child(
                                div()
                                    .h(px(28.0))
                                    .px(px(12.0))
                                    .rounded(px(8.0))
                                    .border(px(0.5))
                                    .border_color(p.alias_border_l2)
                                    .flex()
                                    .items_center()
                                    .text_size(px(13.0))
                                    .when(!busy, |button| {
                                        button.cursor_pointer().on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                            let _ = cancel_entity.update(cx, |_, cx| {
                                                Self::emit_action(cx, LiveshareShareDialogAction::Close);
                                            });
                                        })
                                    })
                                    .child(self.text("dialog.cancel")),
                            )
                            .child(
                                div()
                                    .h(px(28.0))
                                    .px(px(12.0))
                                    .rounded(px(8.0))
                                    .flex()
                                    .items_center()
                                    .bg(if create_enabled { p.alias_brand_primary } else { p.alias_bg_layer_2 })
                                    .text_size(px(13.0))
                                    .text_color(if create_enabled { gpui::rgb(0xffffff) } else { p.alias_label_tertiary })
                                    .when(create_enabled, |button| {
                                        button.cursor_pointer().on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                            let _ = create_entity.update(cx, |_, cx| {
                                                Self::emit_action(cx, LiveshareShareDialogAction::Create);
                                            });
                                        })
                                    })
                                    .child(if busy {
                                        self.text("dialog.creating")
                                    } else if controller.relay.testing() {
                                        self.text("dialog.testing")
                                    } else {
                                        self.text("dialog.create")
                                    }),
                            )
                    })
                    .when(link_exists, |footer| {
                        footer
                            .when(edit_dirty, |footer| {
                                footer.child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(if controller.edit.discard_warned { p.alias_state_warn_primary } else { p.alias_label_secondary })
                                        .child(self.text(if controller.edit.discard_warned {
                                            "dialog.permissions.discard"
                                        } else {
                                            "dialog.permissions.unsaved"
                                        })),
                                )
                            })
                            .child(div().flex_1())
                            .child(
                                div()
                                    .h(px(28.0))
                                    .px(px(12.0))
                                    .rounded(px(8.0))
                                    .border(px(0.5))
                                    .border_color(p.alias_border_l2)
                                    .flex()
                                    .items_center()
                                    .text_size(px(13.0))
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                        let _ = done_entity.update(cx, |view, cx| {
                                            match view.controller.request_close(view.creating) {
                                                ShareCloseDecision::Close => Self::emit_action(cx, LiveshareShareDialogAction::Done),
                                                ShareCloseDecision::WarnDiscard => cx.notify(),
                                                ShareCloseDecision::CreatingIgnored => {}
                                            }
                                        });
                                    })
                                    .child(self.text("dialog.done")),
                            )
                            .child(
                                div()
                                    .h(px(28.0))
                                    .px(px(12.0))
                                    .rounded(px(8.0))
                                    .flex()
                                    .items_center()
                                    .bg(if save_enabled { p.alias_brand_primary } else { p.alias_bg_layer_2 })
                                    .text_size(px(13.0))
                                    .text_color(if save_enabled { gpui::rgb(0xffffff) } else { p.alias_label_tertiary })
                                    .when(save_enabled, |button| {
                                        button.cursor_pointer().on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                            let _ = save_entity.update(cx, |_, cx| {
                                                Self::emit_action(cx, LiveshareShareDialogAction::SavePermissions);
                                            });
                                        })
                                    })
                                    .child(self.text(if controller.edit.save_busy {
                                        "dialog.permissions.saving"
                                    } else {
                                        "dialog.permissions.save"
                                    })),
                            )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_warns_once_then_closes() {
        let mut controller = ShareDialogController::new("s", "title", "", Locale::En);
        controller.edit.stored_mode = Some(ViewerSessionMode::View);
        controller.edit.pick_mode(ViewerSessionMode::Write);
        assert_eq!(
            controller.request_close(false),
            ShareCloseDecision::WarnDiscard
        );
        assert_eq!(controller.request_close(false), ShareCloseDecision::Close);
    }

    #[test]
    fn status_prioritizes_unsaved_relay_over_login() {
        let mut controller = ShareDialogController::new("s", "title", "", Locale::En);
        controller.relay.state = Some(crate::units::u058c::RelayState {
            override_: None,
            effective: Some("https://relay.example".into()),
        });
        controller.relay.edit_draft("https://other.example");
        controller.login = Some(OwnerLoginAttempt {
            phase: OwnerLoginPhase::Waiting,
            failure: None,
        });
        assert_eq!(
            controller.status_line(),
            "This address is not saved yet; save it to put it in force."
        );
    }

    #[test]
    fn humanized_plugin_names_match_package_fallback_rules() {
        assert_eq!(humanize_plugin_name("dsh-browser-use"), "Browser use");
        assert_eq!(humanize_plugin_name("experimental-forge-git"), "Forge git");
    }
}
