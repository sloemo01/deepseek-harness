//! The page's own statement of why it is not showing the shared Session, and what the
//! reader can do.
//!
//! Behavior port of `client/viewer-status-banner.ts`. Every state but `ready` carries a
//! plain statement, most of them a hint, and the ones with something to do offer the
//! action itself: re-read, sign in again, ask the owner, or go back to the share
//! directory. No state ends at an error code the reader cannot use.
//!
//! The content model ([`banner_content`]) is platform-neutral; [`ViewerStatusBannerView`]
//! is the native GPUI render adapter that replaces the served-page DOM element. Element
//! ids of the DOM original map to stable node identities so accessibility structure —
//! one status region with `role=status`/`aria-live=polite` semantics — survives the port.

use dsh_ui_prelude::{
    ActiveTheme, Locale, div,
    gpui::{self, InteractiveElement, IntoElement, ParentElement, RenderOnce, Styled, Window},
    px,
};

use crate::units::u049a::liveshare_t;

use super::viewer_status::ViewerStatus;

/// Element id the page's statement owns; one page keeps one.
pub const STATUS_ID: &str = "liveshare-viewer-status";
/// Element id of the statement line inside the banner.
pub const STATUS_MESSAGE_ID: &str = "liveshare-viewer-status-message";
/// Element id of the hint line inside the banner.
pub const STATUS_HINT_ID: &str = "liveshare-viewer-status-hint";

/// One thing the reader can do about the state the page is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum ViewerStatusAction {
    #[serde(rename = "reload")]
    Reload,
    #[serde(rename = "sign-in")]
    SignIn,
    #[serde(rename = "directory")]
    Directory,
    #[serde(rename = "retry")]
    Retry,
}

impl ViewerStatusAction {
    /// Stable element-id suffix for the action's button node.
    pub fn element_id(self) -> &'static str {
        match self {
            Self::Reload => "liveshare-viewer-status-action-reload",
            Self::SignIn => "liveshare-viewer-status-action-sign-in",
            Self::Directory => "liveshare-viewer-status-action-directory",
            Self::Retry => "liveshare-viewer-status-action-retry",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reload => "reload",
            Self::SignIn => "sign-in",
            Self::Directory => "directory",
            Self::Retry => "retry",
        }
    }
}

/// One action a state offers, in the order the page shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusAction {
    pub kind: ViewerStatusAction,
    /// Liveshare locale key of the button label.
    pub label: &'static str,
}

/// What one state states, and the ways out it offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusStep {
    /// Liveshare locale key of the plain statement, without a single internal code.
    pub message: &'static str,
    /// Liveshare locale key of what the reader can do, when the action alone does not say it.
    pub hint: Option<&'static str>,
    /// Actions this state offers, in the order the page shows them.
    pub actions: &'static [StatusAction],
}

/// Every state but `ready` states itself; `ready` shows nothing because the Session
/// speaks for itself.
pub fn status_step(status: ViewerStatus) -> Option<StatusStep> {
    match status {
        ViewerStatus::Ready => None,
        ViewerStatus::Invalid => Some(StatusStep {
            message: "viewer.status.invalid",
            hint: Some("viewer.status.invalidHint"),
            actions: &[StatusAction {
                kind: ViewerStatusAction::Directory,
                label: "viewer.action.directory",
            }],
        }),
        ViewerStatus::Offline => Some(StatusStep {
            message: "viewer.status.offline",
            hint: Some("viewer.status.offlineHint"),
            actions: &[StatusAction {
                kind: ViewerStatusAction::Retry,
                label: "viewer.action.retry",
            }],
        }),
        ViewerStatus::Stopped => Some(StatusStep {
            message: "viewer.status.stopped",
            hint: Some("viewer.status.stoppedHint"),
            actions: &[StatusAction {
                kind: ViewerStatusAction::Directory,
                label: "viewer.action.directory",
            }],
        }),
        ViewerStatus::Expired => Some(StatusStep {
            message: "viewer.status.expired",
            hint: Some("viewer.status.expiredHint"),
            actions: &[StatusAction {
                kind: ViewerStatusAction::Directory,
                label: "viewer.action.directory",
            }],
        }),
        ViewerStatus::Reauthenticate => Some(StatusStep {
            message: "viewer.status.reauthenticate",
            hint: None,
            actions: &[StatusAction {
                kind: ViewerStatusAction::SignIn,
                label: "viewer.action.signIn",
            }],
        }),
        ViewerStatus::Unavailable => Some(StatusStep {
            message: "viewer.status.unavailable",
            hint: Some("viewer.status.unavailableHint"),
            actions: &[StatusAction {
                kind: ViewerStatusAction::Reload,
                label: "viewer.action.reload",
            }],
        }),
        ViewerStatus::Connecting => Some(StatusStep {
            message: "viewer.status.connecting",
            hint: None,
            actions: &[],
        }),
    }
}

/// One button the banner offers, with its localized label resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BannerAction {
    pub kind: ViewerStatusAction,
    pub label: String,
}

/// The platform-neutral content of one banner update: the same nodes the DOM original
/// appends, in the same order, with localized copy resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BannerContent {
    /// The plain statement of what happened.
    pub message: String,
    /// What the reader can do about it, when the action alone does not say it.
    pub hint: Option<String>,
    /// Actions this state offers, in the order the page shows them.
    pub actions: Vec<BannerAction>,
}

/// Rebuild the banner's content in place for one state, exactly as the DOM original
/// replaces the element's children: `ready` empties and hides the banner, every other
/// state states itself.
pub fn banner_content(status: ViewerStatus, locale: Locale) -> Option<BannerContent> {
    let step = status_step(status)?;
    Some(BannerContent {
        message: liveshare_t(locale, step.message, &[]),
        hint: step.hint.map(|hint| liveshare_t(locale, hint, &[])),
        actions: step
            .actions
            .iter()
            .map(|action| BannerAction {
                kind: action.kind,
                label: liveshare_t(locale, action.label, &[]),
            })
            .collect(),
    })
}

/// Native GPUI render adapter for the page's statement.
///
/// The DOM original is a fixed element centered below the top edge of the served page,
/// styled by `viewer-status-banner.module.css` (layer-2 background, level-2 border,
/// primary label color) with inline layout metrics: `13px/1.5` type, `12px 16px`
/// padding, `10px` corner radius, centered text, at most `min(640px, 100vw - 32px)` wide.
/// The adapter renders the same visual structure as an absolutely positioned overlay the
/// host viewer page centers horizontally; `ready` renders nothing, matching `display:
/// none`.
#[derive(IntoElement)]
pub struct ViewerStatusBannerView {
    status: ViewerStatus,
    locale: Locale,
    on_action: Option<
        std::sync::Arc<dyn Fn(ViewerStatusAction, &mut Window, &mut gpui::App) + Send + Sync>,
    >,
}

impl ViewerStatusBannerView {
    pub fn new(status: ViewerStatus, locale: Locale) -> Self {
        Self {
            status,
            locale,
            on_action: None,
        }
    }

    /// Bind the performer of the actions the reader asks for; the oracle wires each
    /// button's click to the page's action callback.
    pub fn on_action(
        mut self,
        handler: impl Fn(ViewerStatusAction, &mut Window, &mut gpui::App) + Send + Sync + 'static,
    ) -> Self {
        self.on_action = Some(std::sync::Arc::new(handler));
        self
    }
}

impl RenderOnce for ViewerStatusBannerView {
    fn render(self, _window: &mut Window, cx: &mut gpui::App) -> impl IntoElement {
        let p = cx.theme().palette;
        let Some(content) = banner_content(self.status, self.locale) else {
            return div().into_any_element();
        };
        let mut banner = div()
            .id(STATUS_ID)
            .max_w(px(640.0))
            .w_full()
            .py(px(12.0))
            .px(px(16.0))
            .rounded(px(10.0))
            .border(px(0.5))
            .border_color(p.alias_border_l2)
            .bg(p.alias_bg_layer_2)
            .text_color(p.alias_label_primary)
            .text_size(px(13.0))
            .line_height(px(19.5))
            .text_center()
            .flex()
            .flex_col()
            .items_center()
            .child(div().id(STATUS_MESSAGE_ID).child(content.message));
        if let Some(hint) = content.hint {
            banner = banner.child(
                div()
                    .id(STATUS_HINT_ID)
                    .opacity(0.8)
                    .text_size(px(12.0))
                    .mt(px(2.0))
                    .child(hint),
            );
        }
        for action in content.actions {
            let label = action.label;
            let handler = self.on_action.clone();
            let kind = action.kind;
            let mut button = div()
                .id(kind.element_id())
                .mt(px(8.0))
                .cursor_pointer()
                .child(label);
            if let Some(handler) = handler {
                button =
                    button.on_mouse_down(gpui::MouseButton::Left, move |_event, window, cx| {
                        handler(kind, window, cx);
                    });
            }
            banner = banner.child(button);
        }
        banner.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_states_nothing() {
        assert!(status_step(ViewerStatus::Ready).is_none());
        assert!(banner_content(ViewerStatus::Ready, Locale::En).is_none());
    }

    #[test]
    fn every_other_state_states_itself_in_order() {
        for (status, message) in [
            (ViewerStatus::Invalid, "viewer.status.invalid"),
            (ViewerStatus::Offline, "viewer.status.offline"),
            (ViewerStatus::Stopped, "viewer.status.stopped"),
            (ViewerStatus::Expired, "viewer.status.expired"),
            (ViewerStatus::Reauthenticate, "viewer.status.reauthenticate"),
            (ViewerStatus::Unavailable, "viewer.status.unavailable"),
            (ViewerStatus::Connecting, "viewer.status.connecting"),
        ] {
            assert_eq!(status_step(status).unwrap().message, message);
        }
    }

    #[test]
    fn actions_match_the_oracle_exactly() {
        let kinds = |status: ViewerStatus| -> Vec<ViewerStatusAction> {
            status_step(status)
                .unwrap()
                .actions
                .iter()
                .map(|action| action.kind)
                .collect()
        };
        assert_eq!(
            kinds(ViewerStatus::Invalid),
            [ViewerStatusAction::Directory]
        );
        assert_eq!(kinds(ViewerStatus::Offline), [ViewerStatusAction::Retry]);
        assert_eq!(
            kinds(ViewerStatus::Stopped),
            [ViewerStatusAction::Directory]
        );
        assert_eq!(
            kinds(ViewerStatus::Expired),
            [ViewerStatusAction::Directory]
        );
        assert_eq!(
            kinds(ViewerStatus::Reauthenticate),
            [ViewerStatusAction::SignIn]
        );
        assert_eq!(
            kinds(ViewerStatus::Unavailable),
            [ViewerStatusAction::Reload]
        );
        assert_eq!(kinds(ViewerStatus::Connecting), []);
    }

    #[test]
    fn hints_are_present_exactly_where_the_oracle_carries_them() {
        assert!(
            status_step(ViewerStatus::Reauthenticate)
                .unwrap()
                .hint
                .is_none()
        );
        assert!(
            status_step(ViewerStatus::Connecting)
                .unwrap()
                .hint
                .is_none()
        );
        assert_eq!(
            status_step(ViewerStatus::Offline).unwrap().hint,
            Some("viewer.status.offlineHint")
        );
    }

    #[test]
    fn content_resolves_localized_copy() {
        let content = banner_content(ViewerStatus::Stopped, Locale::En).unwrap();
        assert_eq!(content.message, "The owner stopped this share.");
        assert_eq!(
            content.hint.as_deref(),
            Some("Ask the owner to turn it back on if you still need access.")
        );
        assert_eq!(content.actions.len(), 1);
        assert_eq!(content.actions[0].label, "Back to shares");
    }
}
