//! Built-in guide tab type definition.

use std::sync::Arc;

use dsh_ui_prelude::ActiveTheme;
use dsh_ui_prelude::gpui::{SharedString, div, prelude::*, px};

use super::guide_icons::glyph_frame;
use crate::units::u161b::contract::GUIDE_KIND;
use crate::units::u161b::registry::{SidebarRightTabDefinition, SidebarRightTabPriority};

/// The shipped guide implementation's registry identity.
pub const GUIDE_ID: &str = "@deepseek-ai/dsh-client-ui-sidebar-right/guide";

/// The guide type recognizes no resource address and is opened by kind.
pub fn guide_definition(
    title: impl Fn() -> String + Send + Sync + 'static,
) -> SidebarRightTabDefinition {
    SidebarRightTabDefinition {
        id: GUIDE_ID.into(),
        kind: GUIDE_KIND.into(),
        multiple: None,
        keep_mounted: None,
        patterns: None,
        priority: Some(SidebarRightTabPriority::Builtin),
        can_open: None,
        title: Arc::new(move |_| title()),
        guide: None,
    }
}

/// Guide chip title: a tertiary 15px compass beside the ordinary chip text.
pub fn guide_title(title: SharedString, cx: &dsh_ui_prelude::gpui::App) -> impl IntoElement {
    let p = cx.theme().palette;
    div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .child(
            div()
                .flex_none()
                .text_color(p.alias_label_tertiary)
                .child(glyph_frame(15.0)),
        )
        .child(title)
}
