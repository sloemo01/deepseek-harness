//! Session-row permission extraction and compact native row rendering.
use super::{viewer_capabilities::read_viewer_capabilities, viewer_permission::tier_value};
use dsh_ui_prelude::{
    Locale,
    gpui::{
        AnyElement, App, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString,
        Styled, div, px,
    },
};
use serde::Deserialize;
use serde_json::Value;
use std::sync::Arc;
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionModePage {
    pub mode: crate::units::u049d::ViewerSessionMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unconfirmed: Option<bool>,
}
impl Default for SessionModePage {
    fn default() -> Self {
        Self {
            mode: crate::units::u049d::ViewerSessionMode::View,
            unconfirmed: None,
        }
    }
}
pub fn read_viewer_session(value: Option<&Value>) -> Option<SessionModePage> {
    let session = value?.as_object()?;
    let mode = session
        .get("mode")
        .map(|m| super::viewer_capabilities::read_session_mode(m))
        .flatten()?;
    Some(SessionModePage {
        mode,
        unconfirmed: (session.get("unconfirmed") == Some(&Value::Bool(true))).then_some(true),
    })
}
pub fn session_mode_page(session: Option<&Value>, capabilities: Option<&Value>) -> SessionModePage {
    read_viewer_session(session).unwrap_or_else(|| {
        let caps = read_viewer_capabilities(capabilities);
        SessionModePage {
            mode: caps.mode,
            unconfirmed: caps.unconfirmed,
        }
    })
}
pub struct ViewerSessionRowPermission {
    pub page: SessionModePage,
    pub on_request_write: Arc<dyn Fn() + Send + Sync>,
}
impl ViewerSessionRowPermission {
    pub fn render(self, locale: Locale, _cx: &App) -> AnyElement {
        let click = self.on_request_write;
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .min_w(px(0.0))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |_event, _window, _cx| click())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .child(SharedString::from(tier_value(&self.page, locale))),
            )
            .into_any_element()
    }
}
