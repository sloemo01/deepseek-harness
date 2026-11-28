//! Native GPUI owner share dialog, header action, and share-management surface.

use dsh_ui_prelude::{
    ActiveTheme, FluentBuilder, Locale, div,
    gpui::{
        self, AnyElement, Context, EventEmitter, FocusHandle, InteractiveElement, IntoElement,
        MouseButton, ParentElement, Render, StatefulInteractiveElement, Styled, Window, actions,
    },
    icon, px,
};

use crate::units::u049d::{
    OwnerShareView, ShareCapabilityGroup, ViewerPluginAccess, ViewerSessionMode,
};

use super::{ClientOwnerIdentityStatus, ShareCreateFormModel, identity_state_line, liveshare_t};

actions!(
    liveshare,
    [OpenShareDialog, CloseShareDialog, ConfirmCreateShare]
);

/// User-visible action emitted by the native LiveShare surface. Integration code maps
/// each action to the owner operations facade; the view itself never guesses host state.
#[derive(Clone, Debug, PartialEq)]
pub enum ShareUiAction {
    Open,
    Close,
    Done,
    Create,
    CopyLink { share_id: String },
    OpenShare { session_id: String },
    StopShare { share_id: String },
    SavePermissions { share_id: String },
    SignIn,
    SaveRelay { relay: String },
    ToggleFork { value: bool },
    SetSessionMode { mode: ViewerSessionMode },
    SetPluginAccess { access: ViewerPluginAccess },
    ToggleCapability { plugin: String, endpoint: String },
}

impl EventEmitter<ShareUiAction> for ShareDialogView {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareDialogMode {
    Create,
    Existing,
    Manage,
}

/// One capability endpoint selection as shown by the picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilitySelection {
    pub plugin: String,
    pub endpoint: String,
    pub selected: bool,
    pub description: Option<String>,
}

/// State for the native share dialog. The owner operation facade supplies and consumes
/// this value; the renderer only reports owner choices as actions.
pub struct ShareDialogView {
    pub focus_handle: FocusHandle,
    pub mode: ShareDialogMode,
    pub locale: Locale,
    pub session_id: String,
    pub session_title: String,
    pub form: ShareCreateFormModel,
    pub identity: ClientOwnerIdentityStatus,
    pub relay_input: String,
    pub relay_saved: Option<String>,
    pub created_link: Option<String>,
    pub shares: Vec<OwnerShareView>,
    pub offered: Vec<ShareCapabilityGroup>,
    pub capability_selection: Vec<CapabilitySelection>,
    pub copied: bool,
    pub unsaved: bool,
    pub loading: bool,
    pub error: String,
    pub stop_confirmation: Option<String>,
}

impl ShareDialogView {
    pub fn new(
        cx: &mut Context<Self>,
        session_id: impl Into<String>,
        session_title: impl Into<String>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            mode: ShareDialogMode::Create,
            locale: Locale::detect(),
            session_id: session_id.into(),
            session_title: session_title.into(),
            form: ShareCreateFormModel::default(),
            identity: super::unknown_owner_identity(),
            relay_input: String::new(),
            relay_saved: None,
            created_link: None,
            shares: Vec::new(),
            offered: Vec::new(),
            capability_selection: Vec::new(),
            copied: false,
            unsaved: false,
            loading: false,
            error: String::new(),
            stop_confirmation: None,
        }
    }

    fn text(&self, key: &str) -> String {
        liveshare_t(self.locale, key, &[])
    }

    fn text_with(&self, key: &str, args: &[(&str, &str)]) -> String {
        liveshare_t(self.locale, key, args)
    }

    pub fn set_mode(&mut self, mode: ShareDialogMode, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.mode = mode;
            self.copied = false;
            cx.notify();
        }
    }

    pub fn set_session_mode(&mut self, mode: ViewerSessionMode, cx: &mut Context<Self>) {
        self.form.session_mode = mode;
        self.unsaved = true;
        cx.emit(ShareUiAction::SetSessionMode { mode });
        cx.notify();
    }

    pub fn set_allows_fork(&mut self, value: bool, cx: &mut Context<Self>) {
        self.form.allows_fork = value;
        self.unsaved = true;
        cx.emit(ShareUiAction::ToggleFork { value });
        cx.notify();
    }

    fn render_mode_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let p = cx.theme().palette;
        let control = |view: &Self, mode: ViewerSessionMode| {
            let selected = view.form.session_mode == mode;
            let label = view.text(match mode {
                ViewerSessionMode::View => "dialog.sessionMode.view",
                ViewerSessionMode::Write => "dialog.sessionMode.write",
            });
            let entity = entity.clone();
            div()
                .id(match mode {
                    ViewerSessionMode::View => "liveshare-mode-view",
                    ViewerSessionMode::Write => "liveshare-mode-write",
                })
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
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    let _ = entity.update(cx, |view, cx| view.set_session_mode(mode, cx));
                })
                .child(label)
                .into_any_element()
        };
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(control(self, ViewerSessionMode::View))
            .child(control(self, ViewerSessionMode::Write))
            .into_any_element()
    }

    fn render_permission_block(&self, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let p = cx.theme().palette;
        let mode = self.form.session_mode;
        let fork_entity = entity.clone();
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
                                    .child(self.text("dialog.sessionMode")),
                            )
                            .child(self.render_mode_control(cx)),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .text_color(p.alias_label_secondary)
                            .child(self.text(match mode {
                                ViewerSessionMode::View => "dialog.sessionMode.hint.view",
                                ViewerSessionMode::Write => "dialog.sessionMode.hint.write",
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .line_height(px(18.0))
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
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(p.alias_label_primary)
                                    .child(self.text("dialog.allowsFork")),
                            )
                            .child(
                                div()
                                    .id("liveshare-allow-fork")
                                    .w(px(36.0))
                                    .h(px(20.0))
                                    .rounded_full()
                                    .border(px(0.5))
                                    .border_color(p.alias_border_l2)
                                    .bg(if self.form.allows_fork {
                                        p.alias_brand_primary
                                    } else {
                                        p.alias_bg_layer_1
                                    })
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                        let _ = fork_entity.update(cx, |view, cx| {
                                            let next = !view.form.allows_fork;
                                            view.set_allows_fork(next, cx);
                                        });
                                    })
                                    .child(
                                        div()
                                            .size(px(14.0))
                                            .mt(px(2.0))
                                            .ml(if self.form.allows_fork {
                                                px(18.0)
                                            } else {
                                                px(2.0)
                                            })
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
            .child(self.render_capabilities(cx))
            .into_any_element()
    }

    fn render_capabilities(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette;
        let view_entity = cx.entity();
        let mut plugins = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .max_h(px(260.0))
            .pr(px(4.0));
        if self.offered.is_empty() {
            plugins = plugins.child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_label_secondary)
                    .child(self.text("dialog.capabilities.empty")),
            );
        } else {
            for offer in &self.offered {
                let selected_count = self
                    .capability_selection
                    .iter()
                    .filter(|item| item.plugin == offer.plugin && item.selected)
                    .count();
                let total = offer.endpoints.len();
                let summary = if selected_count == 0 {
                    self.text("dialog.capabilities.tier.none")
                } else if selected_count == total {
                    self.text("dialog.capabilities.tier.all")
                } else {
                    self.text("dialog.capabilities.partial")
                };
                let mut methods = div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .max_h(px(180.0))
                    .pl(px(8.0));
                for endpoint in &offer.endpoints {
                    let item = self
                        .capability_selection
                        .iter()
                        .find(|item| item.plugin == offer.plugin && item.endpoint == *endpoint);
                    let selected = item.is_some_and(|item| item.selected);
                    let plugin_name = offer.plugin.clone();
                    let endpoint_name = endpoint.clone();
                    let toggle_entity = view_entity.clone();
                    methods = methods.child(
                        div()
                            .id("liveshare-capability-method")
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                let plugin = plugin_name.clone();
                                let endpoint = endpoint_name.clone();
                                let _ = toggle_entity.update(cx, |view, cx| {
                                    if let Some(item) =
                                        view.capability_selection.iter_mut().find(|item| {
                                            item.plugin == plugin && item.endpoint == endpoint
                                        })
                                    {
                                        item.selected = !item.selected;
                                        view.unsaved = true;
                                        cx.emit(ShareUiAction::ToggleCapability {
                                            plugin,
                                            endpoint,
                                        });
                                        cx.notify();
                                    }
                                });
                            })
                            .text_size(px(12.0))
                            .text_color(p.alias_label_primary)
                            .child(
                                div()
                                    .size(px(12.0))
                                    .rounded(px(3.0))
                                    .border(px(0.5))
                                    .border_color(if selected {
                                        p.alias_brand_primary
                                    } else {
                                        p.alias_border_l2
                                    })
                                    .bg(if selected {
                                        p.alias_brand_primary
                                    } else {
                                        p.alias_bg_layer_1
                                    })
                                    .when(selected, |box_| {
                                        box_.child(icon("check-outline").size(10.0))
                                    }),
                            )
                            .child(endpoint.clone()),
                    );
                }
                plugins = plugins.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(px(12.0))
                                .child(
                                    div()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(p.alias_label_primary)
                                        .child(offer.plugin.clone()),
                                )
                                .child(div().text_color(p.alias_label_secondary).child(summary)),
                        )
                        .child(methods),
                );
            }
        }
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .pt(px(14.0))
            .border_t(px(0.5))
            .border_color(p.alias_border_l2)
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(p.alias_label_secondary)
                    .child(self.text("dialog.capabilities")),
            )
            .child(plugins)
            .into_any_element()
    }

    fn render_link(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = cx.theme().palette;
        let link = self.created_link.clone()?;
        let entity = cx.entity();
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(13.0))
                        .text_color(p.alias_label_primary)
                        .child(self.text("dialog.shareLink")),
                )
                .child(
                    div()
                        .min_w(px(0.0))
                        .flex_1()
                        .text_size(px(12.0))
                        .text_color(p.alias_brand_primary)
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(link),
                )
                .child(
                    div()
                        .id("liveshare-copy-link")
                        .h(px(24.0))
                        .px(px(8.0))
                        .rounded_full()
                        .border(px(0.5))
                        .border_color(p.alias_border_l2)
                        .text_size(px(12.0))
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            let _ = entity.update(cx, |view, cx| {
                                view.copied = true;
                                cx.emit(ShareUiAction::CopyLink {
                                    share_id: String::new(),
                                });
                                cx.notify();
                            });
                        })
                        .child(if self.copied {
                            self.text("dialog.copied")
                        } else {
                            self.text("dialog.copy")
                        }),
                )
                .into_any_element(),
        )
    }

    fn render_manage_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette;
        let view_entity = cx.entity();
        let mut list = div().flex().flex_col().gap(px(8.0));
        if self.loading {
            list = list.child(
                div()
                    .text_size(px(12.0))
                    .text_color(p.alias_label_secondary)
                    .child(self.text("manage.loading")),
            );
        } else if self.shares.is_empty() {
            list = list.child(
                div()
                    .text_size(px(12.0))
                    .text_color(p.alias_label_secondary)
                    .child(self.text("manage.empty")),
            );
        } else {
            for share in &self.shares {
                let status = if share.online {
                    self.text("dialog.share.online")
                } else {
                    self.text("dialog.share.offline")
                };
                let status_color = if share.online {
                    p.alias_state_success_primary
                } else {
                    p.alias_label_secondary
                };
                list = list.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .p(px(10.0))
                        .rounded(px(8.0))
                        .border(px(0.5))
                        .border_color(p.alias_border_l2)
                        .text_size(px(12.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .min_w(px(0.0))
                                        .flex_1()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .child(share.session_title.clone()),
                                )
                                .child(div().flex_none().text_color(status_color).child(status)),
                        )
                        .child(
                            div()
                                .text_color(p.alias_brand_primary)
                                .child(share.link.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_color(p.alias_label_tertiary)
                                .child(share.created_at.clone())
                                .child({
                                    let open_entity = view_entity.clone();
                                    let stop_entity = view_entity.clone();
                                    let open_session = share.session_id.clone();
                                    let stop_share = share.share_id.clone();
                                    div()
                                        .flex()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .id("liveshare-manage-open")
                                                .text_color(p.alias_label_secondary)
                                                .cursor_pointer()
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    move |_, _, cx| {
                                                        let session_id = open_session.clone();
                                                        let _ = open_entity.update(cx, |_, cx| {
                                                            cx.emit(ShareUiAction::OpenShare {
                                                                session_id,
                                                            })
                                                        });
                                                    },
                                                )
                                                .child(self.text("dialog.open")),
                                        )
                                        .child(
                                            div()
                                                .id("liveshare-manage-stop")
                                                .text_color(p.alias_state_error_primary)
                                                .cursor_pointer()
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    move |_, _, cx| {
                                                        let share_id = stop_share.clone();
                                                        let _ =
                                                            stop_entity.update(cx, |view, cx| {
                                                                view.stop_confirmation =
                                                                    Some(share_id.clone());
                                                                cx.emit(ShareUiAction::StopShare {
                                                                    share_id,
                                                                });
                                                                cx.notify();
                                                            });
                                                    },
                                                )
                                                .child(self.text("dialog.stop")),
                                        )
                                }),
                        ),
                );
            }
        }
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .pt(px(12.0))
            .border_t(px(0.5))
            .border_color(p.alias_border_l2)
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(p.alias_label_secondary)
                    .child(self.text("dialog.outgoing")),
            )
            .child(list)
            .into_any_element()
    }
}

impl Render for ShareDialogView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let title = if self.mode == ShareDialogMode::Manage {
            self.text("manage.title")
        } else {
            self.text("dialog.title")
        };
        let entity = cx.entity();
        let close_entity = entity.clone();
        let create_entity = entity.clone();
        let identity_line = identity_state_line(self.locale, &self.identity);
        let can_create = self.form.can_create(&super::ClientOwnerIdentityStatus {
            state: self.identity.state,
            relay: self.identity.relay.clone(),
            display_name: self.identity.display_name.clone(),
            avatar_url: self.identity.avatar_url.clone(),
            subject_id: self.identity.subject_id.clone(),
            expires_at: self.identity.expires_at.clone(),
            renewed: self.identity.renewed,
        });
        div()
            .track_focus(&self.focus_handle)
            .key_context("LiveShareShareDialog")
            .w(px(520.0))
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
                                    .child(title),
                            )
                            .child(
                                div()
                                    .max_w(px(280.0))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_size(px(12.0))
                                    .text_color(p.alias_label_secondary)
                                    .child(self.session_title.clone()),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("liveshare-dialog-close")
                            .size(px(24.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(p.alias_label_secondary)
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                let _ =
                                    close_entity.update(cx, |_, cx| cx.emit(ShareUiAction::Close));
                            })
                            .child(icon("close-outline").size(16.0)),
                    ),
            )
            .child(
                div()
                    .id("liveshare-dialog-body")
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .px(px(16.0))
                    .pb(px(4.0))
                    .overflow_y_scroll()
                    .child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(20.0))
                            .text_color(p.alias_label_secondary)
                            .child(self.text_with(
                                "dialog.description",
                                &[("title", &self.session_title)],
                            )),
                    )
                    .when(!identity_line.is_empty(), |body| {
                        body.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(p.alias_state_warn_primary)
                                        .child(identity_line.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(p.alias_brand_primary)
                                        .child(self.text("dialog.identity.verify")),
                                ),
                        )
                    })
                    .when_some(self.render_link(cx), |body, link| body.child(link))
                    .when(self.mode != ShareDialogMode::Manage, |body| {
                        body.child(self.render_permission_block(cx))
                    })
                    .when(self.mode == ShareDialogMode::Manage, |body| {
                        body.child(self.render_manage_list(cx))
                    })
                    .when(!self.error.is_empty(), |body| {
                        body.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.alias_state_error_primary)
                                .child(self.error.clone()),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .text_color(p.alias_label_secondary)
                            .child(self.text("dialog.help")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .pt(px(12.0))
                    .pb(px(16.0))
                    .child(
                        div()
                            .id("liveshare-dialog-done")
                            .h(px(28.0))
                            .px(px(12.0))
                            .rounded(px(8.0))
                            .flex()
                            .items_center()
                            .text_size(px(13.0))
                            .text_color(p.alias_label_primary)
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                let _ = entity.update(cx, |_, cx| cx.emit(ShareUiAction::Done));
                            })
                            .child(self.text("dialog.done")),
                    )
                    .when(self.mode == ShareDialogMode::Create, |footer| {
                        footer.child(
                            div()
                                .id("liveshare-create")
                                .h(px(28.0))
                                .px(px(12.0))
                                .rounded(px(8.0))
                                .flex()
                                .items_center()
                                .bg(if can_create {
                                    p.alias_brand_primary
                                } else {
                                    p.alias_bg_layer_2
                                })
                                .text_size(px(13.0))
                                .text_color(if can_create {
                                    gpui::rgb(0xffffff)
                                } else {
                                    p.alias_label_tertiary
                                })
                                .when(can_create, |button| {
                                    button.cursor_pointer().on_mouse_down(
                                        MouseButton::Left,
                                        move |_, _, cx| {
                                            let _ = create_entity
                                                .update(cx, |_, cx| cx.emit(ShareUiAction::Create));
                                        },
                                    )
                                })
                                .child(if self.form.busy {
                                    self.text("dialog.creating")
                                } else {
                                    self.text("dialog.create")
                                }),
                        )
                    }),
            )
    }
}

/// Compact header trigger shown in the conversation header. It preserves the Web trigger's
/// 24px pill geometry and emits the one share-dialog open action.
pub struct ShareActionView {
    pub locale: Locale,
    pub active: bool,
}

impl EventEmitter<ShareUiAction> for ShareActionView {}

impl Render for ShareActionView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let entity = cx.entity();
        div()
            .id("liveshare-share-action")
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(24.0))
            .px(px(8.0))
            .rounded_full()
            .border(px(0.5))
            .border_color(p.alias_border_l2)
            .bg(if self.active {
                p.alias_bg_layer_2
            } else {
                p.alias_bg_layer_1
            })
            .text_size(px(12.0))
            .text_color(p.alias_label_primary)
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                let _ = entity.update(cx, |_, cx| cx.emit(ShareUiAction::Open));
            })
            .child(icon("share-outline").size(14.0))
            .child(liveshare_t(self.locale, "header.action", &[]))
    }
}
