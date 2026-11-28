//! New-Session worktree option: exact base/name derivations, branch menu filtering,
//! and native GPUI presentation.

use std::rc::Rc;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, AnyElement, App, Context, SharedString, Window};
use dsh_ui_prelude::{ActiveTheme, FocusRing, div, icon, px};

use super::copy::{copy, copy_values};
use super::panel::{Action, TextTip};
use super::styles::worktree_toggle as geometry;
use crate::units::u044::branch_name::{LOCAL_REF_PREFIX, REMOTE_REF_PREFIX, branch_label};
use crate::units::u044::types::{
    ForgeBaseBranch, ForgeCheckoutState, ForgePanelState, ForgeWorktreeBases, ForgeWorktreeBlocker,
};

/// One selectable branch row: the branch, the remote it belongs to, and a pinned-row tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BaseRow {
    pub branch: ForgeBaseBranch,
    pub remote: Option<String>,
    pub tag: Option<String>,
}

/// What the option says about a request's base.
pub fn base_text_of(from: Option<&str>, locale: &str) -> String {
    match from {
        None => copy(locale, "worktree.baseHead"),
        Some(from) => copy_values(locale, "worktree.base", &[("branch", branch_label(from))]),
    }
}

/// What the option says about a request that names its branch.
pub fn named_tip_of(name: &str, from: Option<&str>, locale: &str) -> String {
    match from {
        None => copy_values(locale, "worktree.namedTipHead", &[("name", name)]),
        Some(from) => copy_values(
            locale,
            "worktree.namedTip",
            &[("name", name), ("branch", branch_label(from))],
        ),
    }
}

/// Full name of a request's base; earlier panels recorded local branches by short names.
pub fn ref_of(from: Option<&str>) -> Option<String> {
    from.map(|from| {
        if from.starts_with("refs/") {
            from.to_string()
        } else {
            format!("{LOCAL_REF_PREFIX}{from}")
        }
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameParts {
    pub prefix: String,
    pub rest: String,
}

/// A branch name split into a remote's prefix and the rest; local branches have no prefix.
pub fn name_parts(branch: &ForgeBaseBranch, remote: Option<&str>) -> NameParts {
    match remote {
        Some(remote) if branch.r#ref.starts_with(REMOTE_REF_PREFIX) => NameParts {
            prefix: format!("{remote}/"),
            rest: branch
                .name
                .get(remote.len() + 1..)
                .unwrap_or(&branch.name)
                .to_string(),
        },
        _ => NameParts {
            prefix: String::new(),
            rest: branch.name.clone(),
        },
    }
}

/// What the option shows for a panel state, or none while it stays hidden.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeOption {
    pub blocker: Option<ForgeWorktreeBlocker>,
    pub current: Option<String>,
    pub commit: Option<String>,
}

pub fn option_of(state: Option<&ForgePanelState>) -> Option<WorktreeOption> {
    let state = state?;
    if !state.worktree.editable {
        return None;
    }
    let blocker = state.worktree.blocker;
    if blocker == Some(ForgeWorktreeBlocker::NotGit) {
        return None;
    }
    let ForgeCheckoutState::Ready { checkout } = &state.checkout else {
        return None;
    };
    Some(WorktreeOption {
        blocker,
        current: checkout.branch.clone(),
        commit: checkout.commit.clone(),
    })
}

/// Complete immutable presentation state of the toggle, split from GPUI so it is testable
/// and reusable by a future browser-native Rust UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeTogglePresentation {
    pub requested: bool,
    pub usable: bool,
    pub held: bool,
    pub disabled: bool,
    pub from: Option<String>,
    pub name: Option<String>,
    pub branch_text: String,
    pub branch_tip: String,
    pub current_text: String,
    pub current_tip: String,
    pub blocker_tip: String,
}

pub fn presentation_of(
    state: &ForgePanelState,
    option: &WorktreeOption,
    pending: Option<bool>,
    locale: &str,
) -> WorktreeTogglePresentation {
    let held = state.worktree.creation.is_some();
    let requested = pending.unwrap_or(state.worktree.request.is_some());
    let usable = option.blocker.is_none();
    let disabled = held || pending.is_some() || (!usable && !requested);
    let current_ref = option
        .current
        .as_deref()
        .map(|current| format!("{LOCAL_REF_PREFIX}{current}"));
    let current = option.current.clone().unwrap_or_else(|| {
        if option.commit.is_none() {
            copy(locale, "checkout.detached")
        } else {
            copy_values(
                locale,
                "worktree.detachedTip",
                &[("commit", option.commit.as_deref().unwrap_or_default())],
            )
        }
    });
    let from = if state.worktree.request.is_none() {
        current_ref
    } else {
        state
            .worktree
            .request
            .as_ref()
            .and_then(|request| request.from.clone())
    };
    let name = state
        .worktree
        .request
        .as_ref()
        .and_then(|request| request.name.clone());
    let requested_text = match name.as_deref() {
        None => base_text_of(from.as_deref(), locale),
        Some(name) => named_tip_of(name, from.as_deref(), locale),
    };
    let branch_text = if requested {
        requested_text
    } else {
        current.clone()
    };
    let branch_tip = if requested || option.current.is_none() {
        branch_text.clone()
    } else {
        copy_values(
            locale,
            "worktree.currentBranchTip",
            &[("branch", option.current.as_deref().unwrap_or_default())],
        )
    };
    let blocker_tip = match option.blocker {
        None => copy(locale, "worktree.hint"),
        Some(ForgeWorktreeBlocker::OutsideWritableRoot) => {
            copy(locale, "worktree.blocked.outside-writable-root")
        }
        Some(ForgeWorktreeBlocker::ReadOnly) => copy(locale, "worktree.blocked.read-only"),
        Some(ForgeWorktreeBlocker::NotGit) => copy(locale, "worktree.blocked.not-git"),
    };
    let current_text = current;
    let current_tip = if option.current.is_none() {
        current_text.clone()
    } else {
        copy_values(
            locale,
            "worktree.currentBranchTip",
            &[("branch", option.current.as_deref().unwrap_or_default())],
        )
    };
    WorktreeTogglePresentation {
        requested,
        usable,
        held,
        disabled,
        from,
        name,
        branch_text,
        branch_tip,
        current_text,
        current_tip,
        blocker_tip,
    }
}

/// Branch menu rows grouped exactly as the TypeScript menu arranges them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorktreeMenuModel {
    pub pinned: Vec<BaseRow>,
    pub local: Vec<BaseRow>,
    pub remotes: Vec<RemoteRows>,
    pub empty: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteRows {
    pub name: String,
    pub repository: Option<String>,
    pub rows: Vec<BaseRow>,
}

fn matches_query(branch: &ForgeBaseBranch, needle: &str) -> bool {
    branch.name.to_lowercase().contains(needle)
}

pub fn worktree_menu_model(
    bases: Option<&ForgeWorktreeBases>,
    query: &str,
    locale: &str,
) -> WorktreeMenuModel {
    let Some(value) = bases else {
        return WorktreeMenuModel {
            empty: true,
            ..Default::default()
        };
    };
    let needle = query.trim().to_lowercase();
    let mut pinned = Vec::new();
    if let Some(current) = value
        .current
        .as_ref()
        .filter(|branch| matches_query(branch, &needle))
    {
        pinned.push(BaseRow {
            branch: current.clone(),
            remote: None,
            tag: Some(copy(locale, "worktree.currentBranch")),
        });
    }
    for default in &value.defaults {
        let branch = ForgeBaseBranch {
            r#ref: default.r#ref.clone(),
            name: default.name.clone(),
        };
        if matches_query(&branch, &needle) {
            pinned.push(BaseRow {
                branch,
                remote: Some(default.remote.clone()),
                tag: Some(copy(locale, "worktree.remoteDefault")),
            });
        }
    }
    let local = value
        .local
        .iter()
        .filter(|branch| matches_query(branch, &needle))
        .cloned()
        .map(|branch| BaseRow {
            branch,
            remote: None,
            tag: None,
        })
        .collect::<Vec<_>>();
    let remotes = value
        .remotes
        .iter()
        .filter_map(|remote| {
            let rows = remote
                .branches
                .iter()
                .filter(|branch| matches_query(branch, &needle))
                .cloned()
                .map(|branch| BaseRow {
                    branch,
                    remote: Some(remote.name.clone()),
                    tag: None,
                })
                .collect::<Vec<_>>();
            (!rows.is_empty()).then(|| RemoteRows {
                name: remote.name.clone(),
                repository: remote.repository.clone(),
                rows,
            })
        })
        .collect::<Vec<_>>();
    let empty = pinned.is_empty() && local.is_empty() && remotes.is_empty();
    WorktreeMenuModel {
        pinned,
        local,
        remotes,
        empty,
    }
}

/// Result of choosing a base row: choosing the already-selected row only closes the menu.
pub fn menu_pick_request(
    reference: &str,
    chosen: Option<&str>,
    name: Option<String>,
) -> Option<(Option<String>, Option<String>)> {
    (Some(reference) != chosen).then(|| (Some(reference.to_string()), name))
}

pub type RequestWorktree = Rc<dyn Fn(Option<String>, Option<String>)>;
pub type SearchBases = Rc<dyn Fn(&str)>;

/// Native worktree toggle. The host supplies request/cancel effects; pending settlement
/// remains explicit because those effects complete asynchronously outside the view.
pub struct WorktreeToggleView {
    pub presentation: WorktreeTogglePresentation,
    pub bases: Option<ForgeWorktreeBases>,
    pub locale: String,
    pub request: RequestWorktree,
    pub cancel: Action,
    pub name_branch: Action,
    pub search: SearchBases,
    pending: Option<bool>,
    open: bool,
    query: String,
}

impl WorktreeToggleView {
    pub fn new(
        presentation: WorktreeTogglePresentation,
        bases: Option<ForgeWorktreeBases>,
        locale: impl Into<String>,
        request: RequestWorktree,
        cancel: Action,
        name_branch: Action,
        search: SearchBases,
    ) -> Self {
        Self {
            presentation,
            bases,
            locale: locale.into(),
            request,
            cancel,
            name_branch,
            search,
            pending: None,
            open: false,
            query: String::new(),
        }
    }

    pub fn pending(&self) -> Option<bool> {
        self.pending
    }
    pub fn settle_pending(&mut self) {
        self.pending = None;
        self.presentation.disabled = false;
    }
    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
    }
    pub fn menu_open(&self) -> bool {
        self.open
    }

    fn current_chip(&self, cx: &App) -> AnyElement {
        let p = cx.theme().palette;
        let tip = SharedString::from(self.presentation.branch_tip.clone());
        div()
            .id("forge-current-branch")
            .flex()
            .items_center()
            .gap(px(geometry::CONTROL_GAP))
            .h(px(geometry::CONTROL_HEIGHT))
            .px(px(geometry::CONTROL_PADDING_X))
            .max_w(px(geometry::BASE_MAX_WIDTH))
            .rounded(px(5.0))
            .text_size(px(geometry::FONT_SIZE))
            .line_height(px(geometry::LINE_HEIGHT))
            .text_color(p.alias_label_secondary)
            .whitespace_nowrap()
            .tooltip(move |_, cx| cx.new(|_| TextTip(tip.clone())).into())
            .child(
                icon("branch-outline")
                    .size(14.0)
                    .color(p.alias_label_tertiary),
            )
            .child(
                div()
                    .overflow_hidden()
                    .text_color(p.alias_label_primary)
                    .child(self.presentation.branch_text.clone()),
            )
            .into_any_element()
    }

    fn menu_chip(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette;
        let open = self.open;
        let held = self.presentation.held;
        let tip = SharedString::from(if let Some(name) = &self.presentation.name {
            named_tip_of(name, self.presentation.from.as_deref(), &self.locale)
        } else {
            base_text_of(self.presentation.from.as_deref(), &self.locale)
        });
        let label = if let Some(name) = &self.presentation.name {
            let base = base_text_of(self.presentation.from.as_deref(), &self.locale);
            format!("{name} · {base}")
        } else {
            base_text_of(self.presentation.from.as_deref(), &self.locale)
        };
        let mut chip = div()
            .id("forge-base-branch")
            .flex()
            .items_center()
            .gap(px(geometry::BASE_GAP))
            .h(px(geometry::CONTROL_HEIGHT))
            .pl(px(geometry::CONTROL_PADDING_X))
            .pr(px(4.0))
            .max_w(px(if self.presentation.name.is_some() {
                geometry::NAMED_MAX_WIDTH
            } else {
                geometry::BASE_MAX_WIDTH
            }))
            .rounded(px(5.0))
            .text_size(px(geometry::FONT_SIZE))
            .line_height(px(geometry::LINE_HEIGHT))
            .text_color(p.alias_label_secondary)
            .whitespace_nowrap()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .text_color(p.alias_label_primary)
                    .child(label),
            )
            .child(
                icon("chevron-down-outline")
                    .size(12.0)
                    .color(p.alias_label_tertiary),
            )
            .tooltip(move |_, cx| cx.new(|_| TextTip(tip.clone())).into());
        if !held {
            chip = chip
                .tab_index(0)
                .cursor_pointer()
                .focus_ring(cx)
                .hover(|style| style.bg(p.alias_interactive_bg_hover))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open = !this.open;
                    cx.notify();
                }));
        } else {
            chip = chip.opacity(0.55);
        }
        if open {
            chip = chip.bg(p.alias_interactive_bg_hover);
        }
        chip.into_any_element()
    }

    fn checkbox(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette;
        let requested = self.presentation.requested;
        let disabled = self.presentation.disabled;
        let tip = SharedString::from(self.presentation.blocker_tip.clone());
        let mut box_element = div()
            .flex_none()
            .size(px(geometry::CHECKBOX_SIZE))
            .rounded(px(3.0))
            .border(px(0.5))
            .border_color(if requested {
                p.alias_brand_primary
            } else {
                p.alias_border_l4
            })
            .bg(if requested {
                gpui::Hsla::from(p.alias_brand_primary)
            } else {
                gpui_transparent()
            });
        if requested {
            box_element = box_element.child(
                icon("check-outline")
                    .size(12.0)
                    .color(p.alias_label_primary_foreground),
            );
        }
        let mut label = div()
            .id("forge-worktree-checkbox")
            .flex()
            .items_center()
            .gap(px(geometry::CONTROL_GAP))
            .h(px(geometry::CONTROL_HEIGHT))
            .px(px(geometry::CONTROL_PADDING_X))
            .rounded(px(5.0))
            .text_size(px(geometry::FONT_SIZE))
            .line_height(px(geometry::LINE_HEIGHT))
            .text_color(if disabled {
                p.alias_label_dimmed
            } else {
                p.alias_label_secondary
            })
            .whitespace_nowrap()
            .tooltip(move |_, cx| cx.new(|_| TextTip(tip.clone())).into())
            .child(box_element)
            .child(copy(&self.locale, "worktree.label"));
        if !disabled {
            label = label
                .tab_index(0)
                .cursor_pointer()
                .focus_ring(cx)
                .hover(|style| style.bg(p.alias_interactive_bg_hover))
                .on_click(cx.listener(|this, _, _, cx| {
                    let checked = !this.presentation.requested;
                    this.pending = Some(checked);
                    this.presentation.requested = checked;
                    if checked {
                        let from = this.presentation.from.clone();
                        this.presentation.branch_text = base_text_of(from.as_deref(), &this.locale);
                        this.presentation.branch_tip = this.presentation.branch_text.clone();
                        (this.request)(from, None);
                    } else {
                        this.presentation.branch_text = this.presentation.current_text.clone();
                        this.presentation.branch_tip = this.presentation.current_tip.clone();
                        (this.cancel)();
                    }
                    this.presentation.disabled = true;
                    cx.notify();
                }));
        }
        label.into_any_element()
    }
}

fn gpui_transparent() -> gpui::Hsla {
    gpui::transparent_black()
}

impl Render for WorktreeToggleView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let branch = if self.presentation.requested && self.presentation.usable {
            self.menu_chip(cx)
        } else {
            self.current_chip(cx)
        };
        let toggle = self.checkbox(cx);
        let mut root = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(geometry::ROOT_GAP))
            .min_w(px(0.0))
            .child(branch)
            .child(toggle);
        if self.open && self.presentation.requested && self.presentation.usable {
            let menu = worktree_menu_surface(self, cx);
            root = root.child(menu.into_any_element());
        }
        root
    }
}

fn branch_row(
    row: &BaseRow,
    chosen: Option<&str>,
    index: usize,
    pick: Rc<dyn Fn(String)>,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let selected = chosen == Some(row.branch.r#ref.as_str());
    let parts = name_parts(&row.branch, row.remote.as_deref());
    let reference = row.branch.r#ref.clone();
    let mut element = div()
        .id(("forge-worktree-base", index))
        .flex()
        .items_center()
        .gap(px(geometry::OPTION_GAP))
        .min_w(px(0.0))
        .px(px(8.0))
        .py(px(5.0))
        .rounded(px(5.0))
        .cursor_pointer()
        .text_size(px(geometry::MENU_FONT_SIZE))
        .line_height(px(18.0))
        .hover(|style| style.bg(p.alias_interactive_bg_hover))
        .on_click(move |_, _, _| pick(reference.clone()))
        .child(
            icon("branch-outline")
                .size(14.0)
                .color(p.alias_label_tertiary),
        )
        .child(
            div()
                .flex()
                .min_w(px(0.0))
                .overflow_hidden()
                .child(div().text_color(p.alias_label_tertiary).child(parts.prefix))
                .child(div().text_color(p.alias_label_primary).child(parts.rest)),
        );
    if let Some(tag) = &row.tag {
        element = element.child(
            div()
                .flex_none()
                .px(px(geometry::TAG_PADDING_X))
                .rounded(px(3.0))
                .bg(p.alias_interactive_bg_hover)
                .text_size(px(11.0))
                .line_height(px(geometry::TAG_LINE_HEIGHT))
                .text_color(p.alias_label_secondary)
                .child(tag.clone()),
        );
    }
    if selected {
        element = element.child(
            icon("check-outline")
                .size(14.0)
                .color(p.alias_state_business_primary),
        );
    }
    element.into_any_element()
}

fn group_label(text: String, repository: Option<&str>, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .min_w(px(0.0))
        .pt(px(geometry::GROUP_PADDING_TOP))
        .pb(px(geometry::GROUP_PADDING_BOTTOM))
        .px(px(geometry::GROUP_PADDING_X))
        .text_size(px(geometry::GROUP_FONT_SIZE))
        .line_height(px(geometry::GROUP_LINE_HEIGHT))
        .text_color(p.alias_label_tertiary)
        .child(text)
        .children(repository.map(|repository| {
            div()
                .ml_auto()
                .overflow_hidden()
                .font_family("JetBrains Mono, Menlo, monospace")
                .child(repository.to_string())
        }))
        .into_any_element()
}

/// Searchable branch-menu surface. Search text is owned by `WorktreeToggleView`; embedding
/// hosts wire text input to `set_query` and the supplied `search` effect.
pub fn worktree_menu_surface(view: &WorktreeToggleView, cx: &mut App) -> impl IntoElement {
    let p = cx.theme().palette;
    let locale = view.locale.as_str();
    let model = worktree_menu_model(view.bases.as_ref(), &view.query, locale);
    let chosen = ref_of(view.presentation.from.as_deref());
    let choose = view.request.clone();
    let name = view.presentation.name.clone();
    let chosen_for_pick = chosen.clone();
    let pick: Rc<dyn Fn(String)> = Rc::new(move |reference| {
        if let Some((from, next_name)) =
            menu_pick_request(&reference, chosen_for_pick.as_deref(), name.clone())
        {
            choose(from, next_name);
        }
    });
    let mut rows = Vec::new();
    let mut index = 0usize;
    for row in &model.pinned {
        rows.push(branch_row(row, chosen.as_deref(), index, pick.clone(), cx));
        index += 1;
    }
    if !model.local.is_empty() {
        rows.push(group_label(copy(locale, "diff.base.local"), None, cx));
        for row in &model.local {
            rows.push(branch_row(row, chosen.as_deref(), index, pick.clone(), cx));
            index += 1;
        }
    }
    for remote in &model.remotes {
        rows.push(group_label(
            copy_values(locale, "worktree.remoteGroup", &[("remote", &remote.name)]),
            remote.repository.as_deref(),
            cx,
        ));
        for row in &remote.rows {
            rows.push(branch_row(row, chosen.as_deref(), index, pick.clone(), cx));
            index += 1;
        }
    }
    if model.empty {
        rows.push(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(8.0))
                .py(px(12.0))
                .text_color(p.alias_label_secondary)
                .child(copy(locale, "diff.base.empty"))
                .into_any_element(),
        );
    }
    let name_label = if view.presentation.name.is_some() {
        copy(locale, "worktree.name.label")
    } else {
        copy(locale, "worktree.name.add")
    };
    let name_value = view
        .presentation
        .name
        .clone()
        .unwrap_or_else(|| copy(locale, "worktree.name.auto"));
    let name_branch = view.name_branch.clone();
    rows.push(
        div()
            .id("forge-worktree-name-entry")
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(5.0))
            .cursor_pointer()
            .hover(|style| style.bg(p.alias_interactive_bg_hover))
            .on_click(move |_, _, _| name_branch())
            .child(
                icon(if view.presentation.name.is_some() {
                    "edit-outline"
                } else {
                    "plus-outline"
                })
                .size(14.0)
                .color(p.alias_label_tertiary),
            )
            .child(div().text_color(p.alias_label_primary).child(name_label))
            .child(
                div()
                    .ml_auto()
                    .overflow_hidden()
                    .text_color(p.alias_label_tertiary)
                    .child(name_value),
            )
            .into_any_element(),
    );

    div()
        .flex()
        .flex_col()
        .w(px(geometry::MENU_WIDTH))
        .max_h(px(geometry::MENU_ROWS_MAX_HEIGHT))
        .id("forge-worktree-menu-scroll")
        .overflow_y_scroll()
        .rounded(px(7.0))
        .bg(p.menu_surface_fill)
        .shadow(cx.theme().elevation_soft(p.alias_border_l3))
        .text_size(px(geometry::MENU_FONT_SIZE))
        .text_color(p.alias_label_primary)
        .children(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branch(reference: &str, name: &str) -> ForgeBaseBranch {
        ForgeBaseBranch {
            r#ref: reference.into(),
            name: name.into(),
        }
    }

    #[test]
    fn derives_refs_and_display_text() {
        assert_eq!(ref_of(None), None);
        assert_eq!(ref_of(Some("main")).as_deref(), Some("refs/heads/main"));
        assert_eq!(
            ref_of(Some("refs/remotes/o/main")).as_deref(),
            Some("refs/remotes/o/main")
        );
        assert_eq!(base_text_of(None, "en"), "From the current HEAD");
        assert_eq!(base_text_of(Some("refs/heads/main"), "en"), "From main");
    }

    #[test]
    fn splits_remote_prefix() {
        let parts = name_parts(
            &branch("refs/remotes/origin/feature", "origin/feature"),
            Some("origin"),
        );
        assert_eq!(parts.prefix, "origin/");
        assert_eq!(parts.rest, "feature");
        let local = name_parts(&branch("refs/heads/feature", "feature"), None);
        assert_eq!(local.prefix, "");
    }

    #[test]
    fn same_base_pick_only_closes() {
        assert_eq!(
            menu_pick_request("refs/heads/main", Some("refs/heads/main"), None),
            None
        );
        assert_eq!(
            menu_pick_request("refs/heads/x", Some("refs/heads/main"), Some("n".into())),
            Some((Some("refs/heads/x".into()), Some("n".into())))
        );
    }

    #[test]
    fn filters_groups_like_the_menu() {
        let bases = ForgeWorktreeBases {
            current: Some(branch("refs/heads/main", "main")),
            defaults: vec![crate::units::u044::types::ForgeRemoteDefault {
                r#ref: "refs/remotes/origin/main".into(),
                name: "origin/main".into(),
                remote: "origin".into(),
            }],
            local: vec![branch("refs/heads/topic", "topic")],
            remotes: vec![crate::units::u044::types::ForgeRemoteBranches {
                name: "origin".into(),
                repository: Some("o/r".into()),
                branches: vec![branch("refs/remotes/origin/topic", "origin/topic")],
            }],
        };
        let model = worktree_menu_model(Some(&bases), "top", "en");
        assert!(model.pinned.is_empty());
        assert_eq!(model.local.len(), 1);
        assert_eq!(model.remotes[0].rows.len(), 1);
        assert!(!model.empty);
    }
}
