//! GPUI settings rows ported one node at a time from the oracle components:
//! `AppearanceRow.tsx`, `FontSizeRow.tsx`, `FontFamilyRow.tsx`,
//! `FontSettingsGroup.tsx` with their exact module CSS geometry.
//!
//! Deviations from the browser rendering, forced by the medium and documented
//! for integration: the stepper arrow column is always visible (the browser
//! reveals it on hover/focus-within; native hover-group styles do not cover
//! opacity inheritance yet — this matches the oracle's `@media (hover: none)`
//! rendering) and the disclosure chevron swaps direction instead of rotating
//! with a 100ms transition.

use std::sync::Arc;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing,
    gpui::{self, Context, Entity, FocusHandle, Render, Subscription, Window, div, prelude::*},
    icon, px,
};

use crate::units::u138a::{
    FontRole, ThemePreference, ThemeRuntime, locales, normalize_font_family,
};

use super::input::{FamilyFieldEvent, FamilyFieldInput};

fn copy(locale: &str, key: &str) -> String {
    locales::t(locale, key)
}

// ---------------------------------------------------------------------------
// AppearanceRow — figma 501:30012 'Frame 2117131228'.
// ---------------------------------------------------------------------------

/// Appearance preference row: title + three preference cubes. Selection
/// follows the persisted preference, never the resolved active theme.
pub struct AppearanceRow {
    runtime: Arc<ThemeRuntime>,
    locale: String,
    focus: FocusHandle,
}

impl AppearanceRow {
    pub fn new(
        runtime: Arc<ThemeRuntime>,
        locale: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            runtime,
            locale: locale.into(),
            focus: cx.focus_handle(),
        }
    }

    /// Row state mirror: re-render from the service snapshot.
    pub fn sync(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }
}

impl Render for AppearanceRow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let palette = cx.theme().palette;
        let snapshot = self.runtime.snapshot();
        let locale = self.locale.clone();
        // .group: column, gap 8, padding 16/0, hairline separator.
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .py(px(16.0))
            .border_b(px(0.5))
            .border_color(palette.alias_border_l2)
            // .title: 14/22 regular label-primary.
            .child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .text_color(palette.alias_label_primary)
                    .child(copy(&locale, "appearance.title")),
            )
            // .cubeRow: flex, align stretch, gap 8, wrap.
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .children(
                        [
                            (ThemePreference::Light, "appearance.light", "light-outline"),
                            (ThemePreference::Dark, "appearance.dark", "dark-outline"),
                            (ThemePreference::System, "appearance.system", "followsystem-outline"),
                        ]
                        .into_iter()
                        .map(|(preference, label_key, glyph)| {
                            let selected = snapshot.preference == preference;
                            // .themeCube: flex 1 1 180px, centered column, gap 4,
                            // padding 20/32, border 0.5 l4, radius xl, transparent.
                            div()
                                .id(gpui::SharedString::from(format!("appearance-{}", preference.as_str())))
                                .track_focus(&self.focus)
                                .focus_ring(cx)
                                .flex_1()
                                .min_w(px(180.0))
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap(px(4.0))
                                .px(px(32.0))
                                .py(px(20.0))
                                .border(px(0.5))
                                .rounded(px(20.0))
                                .border_color(if selected {
                                    // .selected: platform fill + selected border.
                                    palette.alias_border_selected
                                } else {
                                    palette.alias_border_l4
                                })
                                .when(selected, |style| style.bg(palette.alias_bg_module_platform))
                                .when(!selected, |style| {
                                    style.hover(|style| style.bg(palette.alias_interactive_bg_hover))
                                })
                                .cursor_pointer()
                                .text_size(px(14.0))
                                .line_height(px(22.0))
                                .text_color(palette.alias_label_primary)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Err(error) = this.runtime.set_theme(preference.as_str()) {
                                        dsh_ui_prelude::tracing::error!(%error, "theme preference write failed");
                                    }
                                    cx.notify();
                                }))
                                // Medium-weight artwork at its default 16px size.
                                .child(icon(glyph).medium().color(palette.alias_label_primary))
                                .child(copy(&locale, label_key))
                        }),
                    ),
            )
    }
}

// ---------------------------------------------------------------------------
// FontSizeRow — title + description + stepper pill + unit + disclosure.
// ---------------------------------------------------------------------------

/// Controlled disclosure state for the button expanding more font settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontSizeRowExpander {
    /// Whether the controlled region is shown.
    pub open: bool,
}

impl FontSizeRowExpander {
    /// The disclosure rotation of the oracle (`rotate(180deg)` while open)
    /// expressed as a chevron swap: the arrow points up while expanded.
    pub fn chevron(self) -> &'static str {
        if self.open {
            "chevron-up-outline"
        } else {
            "chevron-down-outline"
        }
    }
}

/// The stepper's clamped write, mirroring `setFontSize(fontSize ± 1)` guarded
/// by the disabled states at the role's `FONT_SIZE_SPECS` range ends.
pub fn stepped_size(current: u32, delta: i32, role: FontRole) -> u32 {
    let spec = role.spec();
    (current as i32 + delta).clamp(spec.min as i32, spec.max as i32) as u32
}

/// One font-size stepper row. Shared by the standalone text row and the code
/// and terminal rows inside the font settings group.
pub fn font_size_row(
    runtime: &Arc<ThemeRuntime>,
    locale: &str,
    role: FontRole,
    expander: Option<FontSizeRowExpander>,
    focus: Option<&FocusHandle>,
    cx: &mut Context<FontSettingsGroup>,
) -> impl gpui::IntoElement {
    let palette = cx.theme().palette;
    let snapshot = runtime.snapshot();
    let value = snapshot.font_sizes.get(role);
    let spec = role.spec();
    let role_key = role.as_str();
    let at_max = value >= spec.max;
    let at_min = value <= spec.min;
    let increase_runtime = Arc::clone(runtime);
    let decrease_runtime = Arc::clone(runtime);
    // .row: flex, center, gap 8, padding 16/0, hairline separator.
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .py(px(16.0))
        .border_b(px(0.5))
        .border_color(palette.alias_border_l2)
        // .rowText: flex 1, min-width 0, column, gap 4, padding-right 48.
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .pr(px(48.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .line_height(px(22.0))
                        .text_color(palette.alias_label_primary)
                        .child(copy(locale, &format!("fontSize.{role_key}.title"))),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(palette.alias_label_tertiary)
                        .child(copy(locale, &format!("fontSize.{role_key}.description"))),
                ),
        )
        // .control: inline-flex, center, gap 8.
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                // .stepper: inline-flex centered, min-width 72, height 36,
                // radius md, module fill.
                .child(
                    div()
                        .min_w(px(72.0))
                        .h(px(36.0))
                        .rounded(px(12.0))
                        .bg(palette.alias_bg_module_platform)
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.0))
                        .px(px(8.0))
                        // .value: min-width 18, centered, 14/22, tabular-nums, primary.
                        .child(
                            div()
                                .min_w(px(18.0))
                                .text_size(px(14.0))
                                .line_height(px(22.0))
                                .text_color(palette.alias_label_primary)
                                .child(value.to_string()),
                        )
                        // .arrows: column, gap 2 (always visible in the native
                        // port; see module docs).
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                // .arrow: 17x12, radius xs, layer-1 wash; disabled
                                // reads label-caption and never fires.
                                .child(
                                    div()
                                        .id(gpui::SharedString::from(format!("font-{role_key}-increase")))
                                        .w(px(17.0))
                                        .h(px(12.0))
                                        .rounded(px(4.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .when(!at_max, |style| {
                                            style.cursor_pointer().on_click(cx.listener(move |_, _, _, cx| {
                                                let current = increase_runtime.snapshot().font_sizes.get(role);
                                                let next = stepped_size(current, 1, role);
                                                if let Err(error) = increase_runtime.set_font_size(role, next) {
                                                    dsh_ui_prelude::tracing::error!(%error, "font size write failed");
                                                }
                                                cx.notify();
                                            }))
                                        })
                                        .child(
                                            icon("chevron-up-outline")
                                                .size(9.0)
                                                .color(if at_max { palette.alias_label_caption } else { palette.alias_label_primary }),
                                        ),
                                )
                                .child(
                                    div()
                                        .id(gpui::SharedString::from(format!("font-{role_key}-decrease")))
                                        .w(px(17.0))
                                        .h(px(12.0))
                                        .rounded(px(4.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .when(!at_min, |style| {
                                            style.cursor_pointer().on_click(cx.listener(move |_, _, _, cx| {
                                                let current = decrease_runtime.snapshot().font_sizes.get(role);
                                                let next = stepped_size(current, -1, role);
                                                if let Err(error) = decrease_runtime.set_font_size(role, next) {
                                                    dsh_ui_prelude::tracing::error!(%error, "font size write failed");
                                                }
                                                cx.notify();
                                            }))
                                        })
                                        .child(
                                            icon("chevron-down-outline")
                                                .size(9.0)
                                                .color(if at_min { palette.alias_label_caption } else { palette.alias_label_primary }),
                                        ),
                                ),
                        ),
                )
                // .unit: 14/22 label-secondary.
                .child(
                    div()
                        .text_size(px(14.0))
                        .line_height(px(22.0))
                        .text_color(palette.alias_label_secondary)
                        .child(copy(locale, "fontSize.unit")),
                )
                .when_some(expander, |control, expander| {
                    // .expander: 24x24, radius xs, transparent, tertiary; the
                    // chevron direction carries the open state (see module docs).
                    control.child(
                        div()
                            .id("font-settings-expander")
                            .when_some(focus, |style, focus| {
                                style.track_focus(focus).focus_ring(cx)
                            })
                            .w(px(24.0))
                            .h(px(24.0))
                            .rounded(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|style| style.bg(palette.alias_interactive_bg_hover))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open = !this.open;
                                cx.notify();
                            }))
                            .child(
                                icon(expander.chevron())
                                    .size(12.0)
                                    .color(palette.alias_label_tertiary),
                            ),
                    )
                }),
        )
}

// ---------------------------------------------------------------------------
// FontFamilyRow — title + description + text field committing on blur/Enter.
// ---------------------------------------------------------------------------

/// Normalize-then-commit exactly as the oracle's `commit` does: the field
/// value is normalized in place and the normalized list is written.
pub fn commit_family(runtime: &ThemeRuntime, role: FontRole, raw: &str) {
    runtime.set_font_family(role, &normalize_font_family(raw));
}

/// One font-family row: shared row chrome plus the editing seat. The seat
/// resets whenever the persisted list changes (the oracle's keyed remount).
pub struct FontFamilyRow {
    runtime: Arc<ThemeRuntime>,
    locale: String,
    role: FontRole,
    field: Entity<FamilyFieldInput>,
    _events: [Subscription; 2],
}

impl FontFamilyRow {
    pub fn new(
        runtime: Arc<ThemeRuntime>,
        locale: impl Into<String>,
        role: FontRole,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let value = runtime.snapshot().font_families.get(role).to_owned();
        let field = cx.new(|cx| FamilyFieldInput::new(&value, window, cx));
        let commit = {
            let runtime = Arc::clone(&runtime);
            move |field: &Entity<FamilyFieldInput>, cx: &mut Context<Self>| {
                let raw = field.read(cx).value().to_owned();
                let normalized = normalize_font_family(&raw);
                if normalized != raw {
                    field.update(cx, |field, cx| field.set_value(&normalized, cx));
                }
                commit_family(&runtime, role, &raw);
            }
        };
        let enter = cx.subscribe(&field, {
            let commit = commit.clone();
            move |this, field, event, cx| {
                if matches!(event, FamilyFieldEvent::Enter) {
                    commit(&field, cx);
                    let _ = this;
                }
            }
        });
        let blur = cx.subscribe(&field, {
            move |_this, field, event, cx| {
                if matches!(event, FamilyFieldEvent::Blur) {
                    commit(&field, cx);
                }
            }
        });
        Self {
            runtime,
            locale: locale.into(),
            role,
            field,
            _events: [enter, blur],
        }
    }

    /// Mirror a new persisted list into the field, matching the oracle's
    /// keyed remount: the field resets whenever the persisted list changes.
    pub fn sync(&mut self, cx: &mut Context<Self>) {
        let persisted = self
            .runtime
            .snapshot()
            .font_families
            .get(self.role)
            .to_owned();
        self.field
            .update(cx, |field, cx| field.set_value(&persisted, cx));
        cx.notify();
    }
}

impl Render for FontFamilyRow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let palette = cx.theme().palette;
        let role_key = self.role.as_str();
        let locale = self.locale.clone();
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .py(px(16.0))
            .border_b(px(0.5))
            .border_color(palette.alias_border_l2)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .pr(px(48.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .line_height(px(22.0))
                            .text_color(palette.alias_label_primary)
                            .child(copy(&locale, &format!("fontFamily.{role_key}.title"))),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .text_color(palette.alias_label_tertiary)
                            .child(copy(&locale, &format!("fontFamily.{role_key}.description"))),
                    ),
            )
            // .field: flex 0 1 240px, min-width 0.
            .child(
                div()
                    .w(px(240.0))
                    .min_w(px(0.0))
                    .flex_shrink()
                    .child(self.field.clone()),
            )
    }
}

// ---------------------------------------------------------------------------
// FontSettingsGroup — the text row plus its disclosure region.
// ---------------------------------------------------------------------------

/// Font settings group: the text font-size row whose disclosure button
/// expands a region holding the family row for each role and the code and
/// terminal size rows. The region starts collapsed on every mount.
pub struct FontSettingsGroup {
    pub(crate) runtime: Arc<ThemeRuntime>,
    locale: String,
    pub(crate) open: bool,
    families: Vec<Entity<FontFamilyRow>>,
    focus: FocusHandle,
}

impl FontSettingsGroup {
    pub fn new(
        runtime: Arc<ThemeRuntime>,
        locale: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            runtime,
            locale: locale.into(),
            open: false,
            families: Vec::new(),
            focus: cx.focus_handle(),
        }
    }

    fn family_rows(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> &[Entity<FontFamilyRow>] {
        if self.families.is_empty() {
            self.families = FontRole::ALL
                .into_iter()
                .map(|role| {
                    cx.new(|cx| {
                        FontFamilyRow::new(
                            Arc::clone(&self.runtime),
                            self.locale.clone(),
                            role,
                            window,
                            cx,
                        )
                    })
                })
                .collect();
        }
        &self.families
    }

    /// Mirror the service snapshot into every child seat.
    pub fn sync(&mut self, cx: &mut Context<Self>) {
        for family in &self.families {
            family.update(cx, |row, cx| row.sync(cx));
        }
        cx.notify();
    }
}

impl Render for FontSettingsGroup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let runtime = Arc::clone(&self.runtime);
        let locale = self.locale.clone();
        let open = self.open;
        let mut group = div().flex().flex_col().child(font_size_row(
            &runtime,
            &locale,
            FontRole::Text,
            Some(FontSizeRowExpander { open }),
            Some(&self.focus.clone()),
            cx,
        ));
        if self.open {
            let rows = self.family_rows(window, cx);
            let family = |index: usize| rows[index].clone();
            // Oracle region order: family(text), family(code), size(code),
            // family(terminal), size(terminal).
            group = group.child(
                div()
                    .id("font-settings-region")
                    .child(family(0))
                    .child(family(1))
                    .child(font_size_row(
                        &runtime,
                        &locale,
                        FontRole::Code,
                        None,
                        None,
                        cx,
                    ))
                    .child(family(2))
                    .child(font_size_row(
                        &runtime,
                        &locale,
                        FontRole::Terminal,
                        None,
                        None,
                        cx,
                    )),
            );
        }
        group
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u138a::{FontFamilies, FontRole, FontSizes};

    #[test]
    fn stepper_clamps_at_the_role_range() {
        let spec = FontRole::Text.spec();
        assert_eq!(stepped_size(spec.max, 1, FontRole::Text), spec.max);
        assert_eq!(stepped_size(spec.min, -1, FontRole::Text), spec.min);
        assert_eq!(stepped_size(14, 1, FontRole::Text), 15);
    }

    #[test]
    fn expander_swaps_chevron_direction() {
        assert_eq!(
            FontSizeRowExpander { open: false }.chevron(),
            "chevron-down-outline"
        );
        assert_eq!(
            FontSizeRowExpander { open: true }.chevron(),
            "chevron-up-outline"
        );
    }

    #[test]
    fn commit_normalizes_before_writing() {
        let runtime = ThemeRuntime::new(None, false, None);
        commit_family(&runtime, FontRole::Text, "  Foo  ,  Bar ");
        let families: FontFamilies = runtime.snapshot().font_families.clone();
        assert_eq!(
            families.get(FontRole::Text),
            normalize_font_family("  Foo  ,  Bar ")
        );
    }

    #[test]
    fn font_sizes_defaults_exist() {
        let _sizes: FontSizes = FontSizes::default();
    }
}
