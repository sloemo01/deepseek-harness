//! Environment rows: checkout state, lost panel stream, and local-change summary.

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{AnyElement, App, Context, Div, SharedString, Window};
use dsh_ui_prelude::{ActiveTheme, FocusRing, div, icon, px};

use super::copy::{copy, copy_values};
use super::panel::{Action, TextTip, small_outline_button};
use crate::units::u044::types::{ForgeCheckoutState, ForgeLocalChanges, ForgePanelState};
use crate::units::u048a::checkout::{CheckoutLabel, checkout_label};
use crate::units::u048a::status::open_change_request_of;

/// Model of the checkout row after the TypeScript early exits have been applied.
pub enum CheckoutRowModel {
    Hidden,
    Failed {
        message: String,
    },
    Ready {
        label: CheckoutLabel,
        restoring: bool,
    },
}

/// Resolve the row exactly in the precedence of `CheckoutRow`.
pub fn checkout_row_model(
    state: Option<&ForgePanelState>,
    home: Option<&str>,
    locale: &str,
) -> CheckoutRowModel {
    let Some(state) = state else {
        return CheckoutRowModel::Hidden;
    };
    let mut translate = |key: &str, values: &[(&str, &str)]| copy_values(locale, key, values);
    match checkout_label(state, home, &mut translate) {
        Some(label) => CheckoutRowModel::Ready {
            restoring: state.worktree.restoration.is_some(),
            label,
        },
        None => match &state.checkout {
            ForgeCheckoutState::Failed { message } => CheckoutRowModel::Failed {
                message: message.clone(),
            },
            _ => CheckoutRowModel::Hidden,
        },
    }
}

/// Local-change totals and whether the menu offers change-request creation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalChangesSummary {
    pub count: usize,
    pub additions: u64,
    pub deletions: u64,
    pub creatable: bool,
}

pub fn local_changes_summary(state: Option<&ForgePanelState>) -> Option<LocalChangesSummary> {
    let state = state?;
    let local = state.local.as_ref()?;
    if local.files.is_empty() {
        return None;
    }
    let mut additions = 0;
    let mut deletions = 0;
    for file in &local.files {
        additions += file.additions;
        deletions += file.deletions;
    }
    Some(LocalChangesSummary {
        count: local.files.len(),
        additions,
        deletions,
        creatable: state.repository.is_some()
            && open_change_request_of(&state.checkout, &state.change_requests).is_none(),
    })
}

pub fn local_changes_summary_of(local: &ForgeLocalChanges) -> LocalChangesSummary {
    let mut summary = LocalChangesSummary {
        count: local.files.len(),
        ..Default::default()
    };
    for file in &local.files {
        summary.additions += file.additions;
        summary.deletions += file.deletions;
    }
    summary
}

fn row_frame(children: Vec<AnyElement>) -> Div {
    div()
        .flex()
        .items_center()
        .min_h(px(28.0))
        .gap(px(8.0))
        .children(children)
}

fn row_icon(name: &'static str, warning: bool, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    icon(name).size(16.0).color(if warning {
        p.alias_state_warn_primary
    } else {
        p.alias_label_tertiary
    })
}

fn reason_button(message: String, action: Option<Action>, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    let tip = SharedString::from(message);
    let button = div()
        .id("forge-row-reason")
        .flex()
        .items_center()
        .justify_center()
        .size(px(24.0))
        .rounded(px(4.0))
        .text_color(p.alias_label_tertiary)
        .tooltip(move |_, cx| cx.new(|_| TextTip(tip.clone())).into())
        .child(icon("info-outline").size(16.0));
    match action {
        Some(action) => button
            .tab_index(0)
            .cursor_pointer()
            .focus_ring(cx)
            .hover(|style| style.text_color(p.alias_label_primary))
            .on_click(move |_, _, _| action())
            .into_any_element(),
        None => button.into_any_element(),
    }
}

/// Failed-inspection checkout row.
pub fn checkout_failed_row(
    message: String,
    locale: &str,
    show_reason: Option<Action>,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    row_frame(vec![
        row_icon("warning-triangle-outline", true, cx).into_any_element(),
        div()
            .flex_1()
            .overflow_hidden()
            .text_size(px(13.0))
            .line_height(px(20.0))
            .text_color(p.alias_state_warn_primary)
            .child(copy(locale, "checkout.failed"))
            .into_any_element(),
        reason_button(message, show_reason, cx),
    ])
}

/// Checkout row for a ready or removed worktree checkout.
pub fn checkout_row(
    label: &CheckoutLabel,
    restoring: bool,
    restore: Action,
    open_menu: Option<Action>,
    locale: &str,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let mut name = String::new();
    if label.detached {
        name.push_str(&copy(locale, "checkout.detached"));
    }
    if let Some(branch) = &label.name {
        if !name.is_empty() {
            name.push_str(" · ");
        }
        name.push_str(branch);
    }
    let tooltip = SharedString::from(label.tooltip.clone());
    let mut body = div()
        .flex()
        .flex_1()
        .items_center()
        .gap(px(8.0))
        .min_w(px(0.0))
        .child(row_icon(
            if label.missing {
                "warning-triangle-outline"
            } else {
                "branch-outline"
            },
            label.missing,
            cx,
        ))
        .child(
            div()
                .id("forge-checkout-name")
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(if label.missing {
                    p.alias_state_warn_primary
                } else {
                    p.alias_label_primary
                })
                .child(SharedString::from(name))
                .tooltip(move |_, cx| cx.new(|_| TextTip(tooltip.clone())).into()),
        );

    let mut trailing = div().flex().items_center().gap(px(8.0)).child(
        div()
            .max_w(px(120.0))
            .overflow_hidden()
            .text_size(px(11.0))
            .line_height(px(12.0))
            .text_color(p.alias_label_tertiary)
            .child(label.kind.clone()),
    );
    if label.missing {
        trailing = trailing.child(small_outline_button(
            "forge-checkout-restore",
            copy(locale, "checkout.restore"),
            (!restoring).then(|| restore.clone()),
            cx,
        ));
    }
    body = body.child(trailing);
    let mut row = row_frame(vec![body.into_any_element()]);
    if !label.missing {
        if let Some(open_menu) = open_menu {
            let menu_label = copy(
                locale,
                if label.worktree {
                    "checkout.worktreeActions"
                } else {
                    "checkout.projectActions"
                },
            );
            let tip = SharedString::from(menu_label);
            row = row.child(
                div()
                    .id("forge-checkout-menu")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(24.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .text_color(p.alias_label_tertiary)
                    .hover(|style| style.bg(p.alias_interactive_bg_hover))
                    .tooltip(move |_, cx| cx.new(|_| TextTip(tip.clone())).into())
                    .on_click(move |_, _, _| open_menu())
                    .child(icon("ellipsis-outline").size(16.0)),
            );
        }
    }
    row
}

/// Lost-stream row, announced as a status in the browser structure.
pub fn connection_row(
    disconnected: bool,
    reconnect: Action,
    locale: &str,
    cx: &App,
) -> Option<Div> {
    if !disconnected {
        return None;
    }
    let p = cx.theme().palette;
    Some(row_frame(vec![
        row_icon("warning-triangle-outline", true, cx).into_any_element(),
        div()
            .flex()
            .flex_1()
            .flex_col()
            .min_w(px(0.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(p.alias_state_warn_primary)
                    .child(copy(locale, "connection.title")),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_label_secondary)
                    .child(copy(locale, "connection.detail")),
            )
            .into_any_element(),
        small_outline_button(
            "forge-connection-retry",
            copy(locale, "retry"),
            Some(reconnect),
            cx,
        )
        .into_any_element(),
    ]))
}

/// Local changes row with its own menu-open state.
pub struct LocalChangesRowView {
    pub summary: LocalChangesSummary,
    pub locale: String,
    pub view: Action,
    pub create: Action,
    open: bool,
}

impl LocalChangesRowView {
    pub fn new(
        summary: LocalChangesSummary,
        locale: impl Into<String>,
        view: Action,
        create: Action,
    ) -> Self {
        Self {
            summary,
            locale: locale.into(),
            view,
            create,
            open: false,
        }
    }

    pub fn menu_open(&self) -> bool {
        self.open
    }
}

impl Render for LocalChangesRowView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let locale = self.locale.as_str();
        let count_text = self.summary.count.to_string();
        let additions_text = self.summary.additions.to_string();
        let deletions_text = self.summary.deletions.to_string();
        let summary_text = copy_values(locale, "changes.local.summary", &[("count", &count_text)]);
        let aria = copy_values(
            locale,
            "changes.local.viewAria",
            &[
                ("count", &count_text),
                ("added", &additions_text),
                ("deleted", &deletions_text),
            ],
        );
        let view = self.view.clone();
        let body = div()
            .id("forge-local-view")
            .flex()
            .flex_1()
            .items_center()
            .gap(px(8.0))
            .min_w(px(0.0))
            .cursor_pointer()
            .tab_index(0)
            .focus_ring(cx)
            .tooltip(move |_, cx| {
                let aria = SharedString::from(aria.clone());
                cx.new(|_| TextTip(aria)).into()
            })
            .on_click(move |_, _, _| view())
            .child(row_icon("files-diff-outline", false, cx))
            .child(
                div()
                    .overflow_hidden()
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(p.alias_label_primary)
                    .child(summary_text),
            );
        let diff = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .text_color(p.alias_state_success_primary)
                    .child(format!("+{}", self.summary.additions)),
            )
            .child(
                div()
                    .text_color(p.alias_state_error_primary)
                    .child(format!("−{}", self.summary.deletions)),
            );
        let row = row_frame(vec![body.into_any_element(), diff.into_any_element()]).child(
            div()
                .id("forge-local-menu-button")
                .flex()
                .items_center()
                .justify_center()
                .size(px(24.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .text_color(p.alias_label_tertiary)
                .hover(|style| style.bg(p.alias_interactive_bg_hover))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open = !this.open;
                    cx.notify();
                }))
                .child(icon("ellipsis-outline").size(16.0)),
        );
        if !self.open {
            return row;
        }
        let view_action = self.view.clone();
        let create_action = self.create.clone();
        let creatable = self.summary.creatable;
        let mut menu = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(4.0))
            .rounded(px(7.0))
            .bg(p.menu_surface_fill)
            .shadow(cx.theme().elevation_soft(p.alias_border_l3));
        for (id, label, action) in [
            (
                "view",
                copy(locale, "change.viewChanges"),
                Some(view_action),
            ),
            (
                "create",
                copy(locale, "changes.local.create"),
                creatable.then_some(create_action),
            ),
        ] {
            if let Some(action) = action {
                menu = menu.child(
                    div()
                        .id((
                            "forge-local-menu",
                            if id == "view" { 0usize } else { 1usize },
                        ))
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .cursor_pointer()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .hover(|style| style.bg(p.alias_interactive_bg_hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open = false;
                            action();
                            cx.notify();
                        }))
                        .child(label),
                );
            }
        }
        row.child(menu)
    }
}

/// Lifecycle adapter mirroring the browser row's refresh triggers. The host calls `mounted`
/// when the row enters the tree and `window_visible` for focus/visibility restoration.
#[derive(Clone, Copy, Debug, Default)]
pub struct CheckoutRefreshTriggers;

impl CheckoutRefreshTriggers {
    pub fn mounted(refresh_if_stale: impl FnOnce()) {
        refresh_if_stale();
    }
    pub fn window_visible(visible: bool, refresh_if_stale: impl FnOnce()) {
        if visible {
            refresh_if_stale();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::ForgeChangedFile;

    #[test]
    fn totals_local_changes() {
        let local = ForgeLocalChanges {
            base: "main".into(),
            files: vec![
                ForgeChangedFile {
                    path: "a".into(),
                    additions: 2,
                    deletions: 1,
                    binary: false,
                },
                ForgeChangedFile {
                    path: "b".into(),
                    additions: 3,
                    deletions: 4,
                    binary: true,
                },
            ],
        };
        let summary = local_changes_summary_of(&local);
        assert_eq!(summary.count, 2);
        assert_eq!(summary.additions, 5);
        assert_eq!(summary.deletions, 5);
    }

    #[test]
    fn visibility_refresh_only_when_visible() {
        let mut calls = 0;
        CheckoutRefreshTriggers::window_visible(false, || calls += 1);
        CheckoutRefreshTriggers::window_visible(true, || calls += 1);
        assert_eq!(calls, 1);
    }
}
