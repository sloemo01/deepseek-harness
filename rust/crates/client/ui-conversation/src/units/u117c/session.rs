//! Conversation session/header state derivation and native GPUI chrome.

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, Window, div, px,
};
use dsh_ui_prelude::{ActiveTheme, FluentBuilder, FocusRing, icon};

use crate::units::u117a::l10n::t as translate;

/// One conversation View tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewTab {
    pub id: String,
    pub label: String,
}

pub const DEFAULT_VIEW_ID: &str = "chat";
pub const FIXED_VIEW_ID: &str = "chat";
pub const TRAJECTORY_VIEW_ID: &str = "trajectory";

/// Resolve a preferred registered View, then Chat, without choosing another View.
pub fn resolve_active_view(tabs: &[ViewTab], selected_id: Option<&str>) -> Option<ViewTab> {
    selected_id
        .and_then(|id| tabs.iter().find(|view| view.id == id).cloned())
        .or_else(|| tabs.iter().find(|view| view.id == DEFAULT_VIEW_ID).cloned())
}

/// Approximate 13px text advance: full-width glyphs one em, other glyphs about half.
pub fn label_needs_tooltip(label: &str) -> bool {
    let mut width = 0usize;
    for glyph in label.chars() {
        width += if is_wide_glyph(glyph) { 13 } else { 7 };
    }
    width > 88
}

fn is_wide_glyph(ch: char) -> bool {
    matches!(
        ch as u32,
        0x1100..=0x115F
            | 0x2E80..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
    )
}

/// Width budget calculation of the View tab row.
pub fn visible_view_limit(row_width: f32) -> usize {
    ((row_width - 48.0) / 120.0).floor().max(1.0) as usize
}

/// Split registered tabs into visible tabs and More entries. Chat is fixed and
/// preferred first; manually pinned tabs follow in registration order.
pub fn split_visible_views(
    tabs: &[ViewTab],
    unpinned: &[String],
    has_entry_actions: bool,
    row_width: f32,
) -> (Vec<ViewTab>, Vec<ViewTab>) {
    let preferred: Vec<ViewTab> = tabs
        .iter()
        .filter(|tab| tab.id == FIXED_VIEW_ID)
        .chain(
            tabs.iter()
                .filter(|tab| tab.id != FIXED_VIEW_ID && !unpinned.iter().any(|id| id == &tab.id)),
        )
        .cloned()
        .collect();
    let visible = if has_entry_actions {
        preferred
            .into_iter()
            .take(visible_view_limit(row_width))
            .collect::<Vec<_>>()
    } else {
        preferred
    };
    let visible_ids: HashSet<&str> = visible.iter().map(|tab| tab.id.as_str()).collect();
    let more = tabs
        .iter()
        .filter(|tab| !visible_ids.contains(tab.id.as_str()))
        .cloned()
        .collect();
    (visible, more)
}

/// One entry handed to `conversation.session.header.views.actions`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewActionEntry {
    pub id: String,
    pub label: String,
    pub pinned: bool,
    pub active: bool,
}

pub fn view_action_entries(
    more_tabs: &[ViewTab],
    unpinned: &[String],
    active_id: Option<&str>,
) -> Vec<ViewActionEntry> {
    more_tabs
        .iter()
        .map(|tab| ViewActionEntry {
            id: tab.id.clone(),
            label: tab.label.clone(),
            pinned: !unpinned.iter().any(|id| id == &tab.id),
            active: Some(tab.id.as_str()) == active_id,
        })
        .collect()
}

/// Minimal Session summary facts needed by breadcrumb derivation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionSummary {
    pub id: String,
    pub display_title: String,
    pub parent_id: Option<String>,
    pub subagent: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionListState {
    pub by_id: BTreeMap<String, SessionSummary>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Breadcrumb {
    pub id: String,
    pub display_title: String,
    pub subagent: bool,
}

/// Derive the subagent ancestry chain ending at `id`; ordinary sessions have
/// only their own crumb. Cycles and missing parents terminate safely.
pub fn derive_ancestry(list: &SessionListState, id: &str) -> Vec<Breadcrumb> {
    let mut chain = Vec::new();
    let mut seen = HashSet::new();
    let mut cursor = Some(id.to_owned());
    while let Some(current_id) = cursor {
        if !seen.insert(current_id.clone()) {
            break;
        }
        let Some(summary) = list.by_id.get(&current_id) else {
            break;
        };
        chain.insert(
            0,
            Breadcrumb {
                id: summary.id.clone(),
                display_title: summary.display_title.clone(),
                subagent: summary.subagent,
            },
        );
        if !summary.subagent {
            break;
        }
        cursor = summary.parent_id.clone();
    }
    chain
}

/// Store-selector equality used by the TypeScript hook: id and display title only.
pub fn equal_breadcrumbs(left: &[Breadcrumb], right: &[Breadcrumb]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(item, other)| item.id == other.id && item.display_title == other.display_title)
}

#[derive(Clone, Debug, PartialEq)]
pub enum ConversationSessionGesture {
    OpenSession(String),
    SelectView(String),
    ToggleMore,
    CloseMore,
    SetPinned { id: String, pinned: bool },
}

pub type ConversationSessionDispatch =
    Rc<dyn Fn(ConversationSessionGesture, &mut Window, &mut App)>;

/// Native header chrome state independent of framework slots.
#[derive(Clone, Debug, PartialEq)]
pub struct ConversationSessionHeaderState {
    pub session_id: String,
    pub hide_chrome: bool,
    pub tabs: Vec<ViewTab>,
    pub selected_id: Option<String>,
    pub unpinned: Vec<String>,
    pub has_entry_actions: bool,
    pub ancestry: Vec<Breadcrumb>,
    pub more_open: bool,
}

impl ConversationSessionHeaderState {
    pub fn active(&self) -> Option<ViewTab> {
        resolve_active_view(&self.tabs, self.selected_id.as_deref())
    }

    pub fn show_tabs(&self) -> bool {
        !self.hide_chrome && self.tabs.len() > 1
    }

    pub fn split(&self, row_width: f32) -> (Vec<ViewTab>, Vec<ViewTab>) {
        split_visible_views(
            &self.tabs,
            &self.unpinned,
            self.has_entry_actions,
            row_width,
        )
    }
}

/// Render title breadcrumbs, actions/corner seats as already-composed native
/// elements, and the View tab strip. `actions`, `utilities`, and `corner` are
/// integration-owned slot compositions; this unit preserves their exact order.
pub fn render_conversation_session_header(
    state: &ConversationSessionHeaderState,
    row_width: f32,
    language: &str,
    actions: Option<AnyElement>,
    utilities: Option<AnyElement>,
    corner: Option<AnyElement>,
    dispatch: &ConversationSessionDispatch,
    cx: &App,
) -> AnyElement {
    let palette = &cx.theme().palette;
    let mut title_cluster = div().flex().items_center().min_w(px(0.0));
    if !state.hide_chrome {
        let mut crumbs = div()
            .flex()
            .items_center()
            .text_size(px(13.0))
            .text_color(palette.alias_label_secondary);
        if state.ancestry.is_empty() {
            crumbs = crumbs.child(
                div()
                    .text_color(palette.alias_label_primary)
                    .child(state.session_id.clone()),
            );
        }
        for (index, crumb) in state.ancestry.iter().enumerate() {
            if index > 0 {
                crumbs = crumbs.child(
                    div()
                        .px(px(3.0))
                        .text_color(palette.alias_label_tertiary)
                        .child("/"),
                );
            }
            let last = index + 1 == state.ancestry.len();
            if last {
                crumbs = crumbs.child(
                    div()
                        .text_color(palette.alias_label_primary)
                        .child(crumb.display_title.clone()),
                );
            } else {
                let click = dispatch.clone();
                let id = crumb.id.clone();
                crumbs = crumbs.child(
                    div()
                        .id(dsh_ui_prelude::gpui::SharedString::from(format!(
                            "conversation-crumb:{id}"
                        )))
                        .cursor_pointer()
                        .focusable()
                        .tab_index(0)
                        .focus_ring(cx)
                        .on_click(move |_, window, cx| {
                            click(
                                ConversationSessionGesture::OpenSession(id.clone()),
                                window,
                                cx,
                            )
                        })
                        .child(crumb.display_title.clone()),
                );
            }
        }
        title_cluster = title_cluster.child(crumbs);
        if let Some(actions) = actions {
            title_cluster = title_cluster.child(div().ml(px(8.0)).child(actions));
        }
    }

    let mut utilities_row = div().flex().items_center().gap(px(2.0)).ml_auto();
    if !state.hide_chrome {
        if let Some(utilities) = utilities {
            utilities_row = utilities_row.child(utilities);
        }
    }
    let mut title_row = div()
        .flex()
        .items_center()
        .w_full()
        .min_h(px(40.0))
        .child(title_cluster)
        .child(utilities_row);
    if let Some(corner) = corner {
        title_row = title_row.child(div().flex().items_center().flex_none().child(corner));
    }

    let mut root = div().flex().flex_col().w_full().child(title_row);

    if state.show_tabs() {
        let (visible, more) = state.split(row_width);
        let active = state.active();
        let mut tablist = div().flex().items_center().gap(px(2.0));
        for tab in visible {
            let selected = active.as_ref().is_some_and(|active| active.id == tab.id);
            let click = dispatch.clone();
            let id = tab.id.clone();
            tablist = tablist.child(
                div()
                    .id(dsh_ui_prelude::gpui::SharedString::from(format!(
                        "conversation-view-tab:{id}"
                    )))
                    .px(px(10.0))
                    .h(px(28.0))
                    .flex()
                    .items_center()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .focusable()
                    .tab_index(0)
                    .focus_ring(cx)
                    .text_color(if selected {
                        palette.alias_label_primary
                    } else {
                        palette.alias_label_secondary
                    })
                    .when(selected, |style| {
                        style.bg(palette.alias_interactive_bg_hover)
                    })
                    .on_click(move |_, window, cx| {
                        click(
                            ConversationSessionGesture::SelectView(id.clone()),
                            window,
                            cx,
                        )
                    })
                    .child(
                        div()
                            .max_w(px(88.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(tab.label.clone()),
                    ),
            );
        }
        let mut tabs_row = div().flex().items_center().min_h(px(36.0)).child(tablist);
        if state.has_entry_actions {
            let current_in_more = active
                .as_ref()
                .is_some_and(|active| more.iter().any(|tab| tab.id == active.id));
            let click = dispatch.clone();
            tabs_row = tabs_row.child(
                div()
                    .id("conversation-more-views")
                    .w(px(28.0))
                    .h(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .focusable()
                    .tab_index(0)
                    .focus_ring(cx)
                    .text_color(if current_in_more {
                        palette.alias_label_primary
                    } else {
                        palette.alias_label_tertiary
                    })
                    .on_click(move |_, window, cx| {
                        click(ConversationSessionGesture::ToggleMore, window, cx)
                    })
                    .child(icon("ellipsis-outline").size(13.0)),
            );
        }
        root = root.child(tabs_row);
    }
    let _ = translate(language, "session.moreViews", &[]);
    root.into_any_element()
}

/// Workspace title helpers shared by the Hero content planner.
pub fn workspace_title_of(path: &str) -> String {
    let trimmed = path.trim_end_matches(|ch| ch == '/' || ch == '\\');
    let separator = trimmed
        .rfind('/')
        .into_iter()
        .chain(trimmed.rfind('\\'))
        .max();
    match separator {
        Some(index) => trimmed[index + 1..].to_owned(),
        None => trimmed.to_owned(),
    }
}

pub fn workspace_label(cwd: &str) -> String {
    let base = workspace_title_of(cwd);
    if base.is_empty() {
        cwd.to_owned()
    } else {
        base
    }
}

pub const DEFAULT_WORKSPACE_DIRECTORY: &str = "default-workspace";

pub fn workspace_display_title(title: &str, localized_default: &str) -> String {
    if title == DEFAULT_WORKSPACE_DIRECTORY {
        localized_default.to_owned()
    } else {
        title.to_owned()
    }
}

/// Workspace facts needed for hero chip resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceSummary {
    pub workspace_id: String,
    pub title: String,
    pub session_ids: Vec<String>,
}

/// Inputs of the chip label flow in `ConversationContent`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceChipResolutionInput {
    pub session_id: Option<String>,
    pub cwd: Option<String>,
    pub workspaces_ready: bool,
    pub workspaces: Vec<WorkspaceSummary>,
    pub pending_workspace_id: Option<String>,
}

fn stored_workspace_chip_title(input: &WorkspaceChipResolutionInput) -> Option<String> {
    let session_workspace = input.session_id.as_ref().and_then(|session_id| {
        input
            .workspaces
            .iter()
            .find(|workspace| workspace.session_ids.iter().any(|id| id == session_id))
    });
    let pending = input.pending_workspace_id.as_ref().and_then(|pending_id| {
        input
            .workspaces
            .iter()
            .find(|workspace| &workspace.workspace_id == pending_id)
    });
    pending
        .map(|workspace| workspace.title.clone())
        .or_else(|| {
            if input.session_id.is_none() {
                None
            } else if let Some(workspace) = session_workspace {
                Some(workspace.title.clone())
            } else if input.workspaces_ready || input.cwd.as_deref().unwrap_or("").is_empty() {
                None
            } else {
                input.cwd.as_deref().map(workspace_label)
            }
        })
}

fn workspace_default_name(language: &str) -> &'static str {
    match language {
        "zh" => "默认工作区",
        "ja" => "デフォルトワークスペース",
        "de" => "Standardarbeitsbereich",
        "es" => "Espacio de trabajo predeterminado",
        "fr" => "Espace de travail par défaut",
        "pt" => "Espaço de trabalho padrão",
        "ru" => "Рабочая область по умолчанию",
        _ => "Default workspace",
    }
}

/// English-locale convenience resolution retained for non-localized adapters.
/// Product renderers must use [`resolve_workspace_chip_title_for_language`].
pub fn resolve_workspace_chip_title(input: &WorkspaceChipResolutionInput) -> Option<String> {
    resolve_workspace_chip_title_for_language(input, "en")
}

/// Resolve the hero workspace chip label through the same top-down flow:
/// pending pick, owning workspace, cwd bridge while loading, otherwise placeholder.
pub fn resolve_workspace_chip_title_for_language(
    input: &WorkspaceChipResolutionInput,
    language: &str,
) -> Option<String> {
    let stored = stored_workspace_chip_title(input)?;
    Some(workspace_display_title(
        &stored,
        workspace_default_name(language),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: &str) -> ViewTab {
        ViewTab {
            id: id.into(),
            label: id.into(),
        }
    }

    #[test]
    fn active_view_prefers_registered_selection_then_chat() {
        let tabs = vec![tab("trajectory"), tab("chat")];
        assert_eq!(
            resolve_active_view(&tabs, Some("trajectory")).unwrap().id,
            "trajectory"
        );
        assert_eq!(
            resolve_active_view(&tabs, Some("missing")).unwrap().id,
            "chat"
        );
        assert_eq!(resolve_active_view(&tabs, None).unwrap().id, "chat");
    }

    #[test]
    fn tooltip_estimate_follows_wide_glyph_width() {
        assert!(!label_needs_tooltip("Chat"));
        assert!(!label_needs_tooltip("轨迹"));
        assert!(label_needs_tooltip("很长的视图名称"));
        assert!(label_needs_tooltip("A very long view name"));
    }

    #[test]
    fn split_keeps_chat_first_and_moves_overflow_to_more() {
        let tabs = vec![
            tab("trajectory"),
            tab("timeline"),
            tab("chat"),
            tab("notes"),
        ];
        let (visible, more) = split_visible_views(&tabs, &[], true, 180.0);
        assert_eq!(
            visible
                .iter()
                .map(|tab| tab.id.as_str())
                .collect::<Vec<_>>(),
            ["chat"]
        );
        assert_eq!(
            more.iter().map(|tab| tab.id.as_str()).collect::<Vec<_>>(),
            ["trajectory", "timeline", "notes"]
        );
    }

    #[test]
    fn ancestry_walks_subagent_parents_and_stops_at_ordinary_owner() {
        let list = SessionListState {
            by_id: BTreeMap::from([
                (
                    "root".into(),
                    SessionSummary {
                        id: "root".into(),
                        display_title: "Root".into(),
                        parent_id: None,
                        subagent: false,
                    },
                ),
                (
                    "parent".into(),
                    SessionSummary {
                        id: "parent".into(),
                        display_title: "Parent".into(),
                        parent_id: Some("root".into()),
                        subagent: true,
                    },
                ),
                (
                    "child".into(),
                    SessionSummary {
                        id: "child".into(),
                        display_title: "Child".into(),
                        parent_id: Some("parent".into()),
                        subagent: true,
                    },
                ),
            ]),
        };
        let chain = derive_ancestry(&list, "child");
        assert_eq!(
            chain
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            ["root", "parent", "child"]
        );
    }

    #[test]
    fn workspace_labels_use_final_path_segment() {
        assert_eq!(workspace_label("/work/project/"), "project");
        assert_eq!(workspace_label("C:\\work\\project\\"), "project");
        assert_eq!(workspace_label("/"), "/");
        assert_eq!(
            workspace_display_title(DEFAULT_WORKSPACE_DIRECTORY, "Default"),
            "Default"
        );
    }
}
