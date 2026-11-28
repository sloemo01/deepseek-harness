//! Native blank-session Hero chrome: fish headline, workspace chip, and shell geometry.

use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, Window, div, px,
};
use dsh_ui_prelude::{ActiveTheme, FishLogo, FluentBuilder, FocusRing, icon};

use crate::units::u117a::l10n::t as translate;

use super::styles::hero as metrics;

#[derive(Clone, Debug, PartialEq)]
pub enum HeroGesture {
    ToggleWorkspaceMenu,
}

pub type HeroDispatch = Rc<dyn Fn(HeroGesture, &mut Window, &mut App)>;

/// Render the workspace chip (folder + label + chevron). Without a label it is
/// the placeholder "Choose workspace" call to action.
pub fn render_workspace_chip(
    label: Option<&str>,
    menu_open: bool,
    language: &str,
    dispatch: &HeroDispatch,
    cx: &App,
) -> AnyElement {
    let palette = &cx.theme().palette;
    let click = dispatch.clone();
    let text = label
        .map(str::to_owned)
        .unwrap_or_else(|| translate(language, "hero.chooseWorkspace", &[]));
    div()
        .id("hero-workspace-chip")
        .h(px(metrics::CHIP_HEIGHT))
        .flex()
        .items_center()
        .gap(px(metrics::CHIP_GAP))
        .max_w(px(360.0))
        .px(px(metrics::CHIP_PADDING_X))
        .rounded(px(8.0))
        .cursor_pointer()
        .focusable()
        .tab_index(0)
        .focus_ring(cx)
        .text_size(px(13.0))
        .line_height(px(20.0))
        .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
        .text_color(palette.alias_label_primary)
        .when(menu_open, |style| {
            style.bg(palette.alias_interactive_bg_hover)
        })
        .on_click(move |_, window, cx| click(HeroGesture::ToggleWorkspaceMenu, window, cx))
        .child(
            icon(if label.is_some() {
                "folder-open"
            } else {
                "folder-close"
            })
            .size(16.0)
            .color(palette.alias_label_primary),
        )
        .child(
            div()
                .max_w(px(360.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(text),
        )
        .child(
            icon("chevron-down-outline")
                .size(12.0)
                .color(palette.alias_label_caption),
        )
        .into_any_element()
}

/// Render the centered hero chrome. Brand-mark replacement content can be
/// supplied by integration; `None` uses the native fish mark.
pub fn render_hero_shell(
    language: &str,
    headline: Option<&str>,
    card_max_width: f32,
    brand_mark: Option<AnyElement>,
    overlay: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let palette = &cx.theme().palette;
    let title = headline
        .map(str::to_owned)
        .unwrap_or_else(|| translate(language, "hero.headline", &[]));
    let mut title_group = div().flex().items_start().gap(px(6.0)).child(
        div()
            .text_size(px(metrics::TITLE_FONT_SIZE))
            .line_height(px(metrics::TITLE_LINE_HEIGHT))
            .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
            .text_color(palette.alias_label_primary)
            .child(title),
    );
    if headline.is_none() {
        title_group = title_group.child(
            div()
                .mt(px(2.0))
                .pt(px(1.0))
                .pb(px(0.0))
                .px(px(metrics::BADGE_PADDING_X))
                .border(px(0.5))
                .border_color(palette.alias_interactive_bg_hover)
                .rounded(px(metrics::BADGE_RADIUS))
                .bg(palette.alias_state_business_tertiary)
                .text_size(px(metrics::BADGE_FONT_SIZE))
                .line_height(px(metrics::BADGE_LINE_HEIGHT))
                .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
                .font_family(dsh_ui_prelude::theme::CODE_FAMILY_STACK[0])
                .whitespace_nowrap()
                .text_color(palette.alias_label_primary_bluish)
                .child(translate(language, "hero.preview", &[])),
        );
    }
    let fish = brand_mark.unwrap_or_else(|| {
        FishLogo::new(metrics::FISH_WIDTH)
            .color(palette.alias_label_primary)
            .into_any_element()
    });
    let mut root = div()
        .flex()
        .items_center()
        .justify_center()
        .h_full()
        .min_w(px(0.0))
        .px(px(metrics::PAGE_PADDING_X))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(metrics::STACK_GAP))
                .w_full()
                .max_w(px(card_max_width))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_center()
                        .gap(px(metrics::HEADLINE_GAP))
                        .child(fish)
                        .child(title_group),
                ),
        );
    if let Some(overlay) = overlay {
        root = root.child(overlay);
    }
    root.into_any_element()
}

/// Hero/workspace row composition order. Slot content is supplied already
/// rendered so this unit stays inside its ownership boundary.
pub fn render_hero_workspace_row(
    chip: AnyElement,
    workspace_menu: Option<AnyElement>,
    agent_preset: Option<AnyElement>,
    options: Option<AnyElement>,
) -> AnyElement {
    let mut row = div()
        .flex()
        .items_center()
        .gap(px(metrics::WORKSPACE_ROW_GAP))
        .min_w(px(0.0))
        .mt(px(metrics::WORKSPACE_ROW_MARGIN_TOP))
        .pl(px(metrics::WORKSPACE_ROW_PADDING_LEFT))
        .pr(px(metrics::WORKSPACE_ROW_PADDING_RIGHT))
        .child(chip);
    if let Some(menu) = workspace_menu {
        row = row.child(menu);
    }
    if let Some(preset) = agent_preset {
        row = row.child(preset);
    }
    if let Some(options) = options {
        row = row.child(
            div()
                .ml_auto()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(options),
        );
    }
    row.into_any_element()
}

/// Resident composer seat wrapper. The child chain is supplied by integration;
/// this shell owns the sticky-floor stacking geometry and region identity.
pub fn render_composer_seat(content: AnyElement) -> AnyElement {
    div()
        .w_full()
        .mt_auto()
        .flex_none()
        .child(content)
        .into_any_element()
}

/// Conversation scroll body structure: selected views above the resident composer seat.
pub fn render_conversation_scroll_body(
    views: Option<AnyElement>,
    composer_seat: AnyElement,
) -> AnyElement {
    let mut body = div().flex().flex_col().w_full().h_full();
    if let Some(views) = views {
        body = body.child(views);
    }
    body.child(composer_seat).into_any_element()
}
