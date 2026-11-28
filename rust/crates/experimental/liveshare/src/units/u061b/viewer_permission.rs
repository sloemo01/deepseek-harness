//! Read-only permission seat for viewer chrome.
use super::{
    viewer_capabilities::ViewerCapabilities,
    viewer_seat::{ViewerSeat, ViewerSeatKind},
    viewer_session_row::SessionModePage,
};
use crate::units::u049a::liveshare_t;
use dsh_ui_prelude::{
    Locale,
    gpui::{AnyElement, App},
};
pub fn tier_value(page: &SessionModePage, locale: Locale) -> String {
    if page.unconfirmed == Some(true) {
        liveshare_t(locale, "viewer.permission.unconfirmed", &[])
    } else {
        liveshare_t(
            locale,
            &format!("dialog.sessionMode.{}", page.mode.as_str()),
            &[],
        )
    }
}
pub fn viewer_permission_seat(
    _capabilities: &ViewerCapabilities,
    page: &SessionModePage,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    ViewerSeat {
        kind: ViewerSeatKind::Permission,
        title: liveshare_t(locale, "viewer.permission.title", &[]),
        value: tier_value(page, locale),
        note: Some(liveshare_t(locale, "viewer.permission.locked", &[])),
        read_only: true,
        on_click: None,
    }
    .render(cx)
}
