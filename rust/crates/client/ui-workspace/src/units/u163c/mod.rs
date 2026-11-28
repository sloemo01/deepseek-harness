//! Native Rust implementation of `packages/client/ui-workspace` unit `u163c`:
//! the Session row actions (pin/archive/rename buttons and dialogs), the
//! structured context-menu contributions, the derived-observable helper, and
//! the keyed Workspace toast notices with their native presentation.

pub mod archive;
pub mod derived;
pub mod menus;
pub mod pin;
pub mod rename;
pub mod session_menu;
pub mod toast;

pub use archive::{
    ArchiveConfirmEvent, ArchiveConfirmForm, ArchiveState, SessionArchiveConfirmEntity,
    SessionArchiveConfirmView, activity_line, archive_button,
};
pub use derived::{Derived, derive_by_value};
pub use menus::{
    SessionMenuAction, SessionMenuContext, SessionMenuInvocation, SessionMenuItem,
    resolve_session_menu,
};
pub use pin::{PinState, pin_button};
pub use rename::{SessionRenameEntity, SessionRenameEvent, SessionRenameForm, SessionRenameView};
pub use toast::{
    WorkspaceToastEvent, WorkspaceToastView, archive_filter_action, display_for_notice,
    select_display,
};

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, App, IntoElement, Render, SharedString, Window, px};
use dsh_ui_prelude::{ActiveTheme, div};

/// Minimal text tooltip matching the shared primitive's single-line style.
pub struct TextTooltip(pub SharedString);

impl Render for TextTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(6.0))
            .bg(palette.alias_bg_layer_3)
            .text_color(palette.alias_label_primary)
            .text_size(px(12.0))
            .line_height(px(18.0))
            .child(self.0.clone())
    }
}

/// Tooltip builder closure for the row action buttons and dialog close
/// glyphs (`Tooltip` of `ui-primitives`, bottom/end placement with the
/// shared 500ms delay being a renderer concern of the integration shell).
pub fn tooltip_text(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| TextTooltip(text.clone())).into()
}
